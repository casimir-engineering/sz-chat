#!/usr/bin/env python3
"""Loopback GitHub Releases emulator for SZ Chat updater tests."""

import argparse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import os
from pathlib import Path
import re

from protocol import ASSETS as PUBLIC_INSTALLERS, CHUNK

# Plain IPAs, profiles and private invitation links never belong in a GitHub release.
ASSETS = {**PUBLIC_INSTALLERS, "SZChat-ios-adhoc.json": "ios-adhoc", "SZChat-ios-adhoc.enc": "ios-adhoc"}

DEFAULT_REPOSITORY = "casimir-engineering/sz-chat"
TAG = re.compile(r"[A-Za-z0-9][A-Za-z0-9._-]{0,95}")

def parse_range(header, size):
    match = re.fullmatch(r"bytes=([0-9]{0,20})-([0-9]{0,20})", header, re.IGNORECASE)
    if size == 0 or not match or not any(match.groups()):
        raise ValueError("unsupported byte range")
    first, last = match.groups()
    if first:
        start = int(first)
        end = min(int(last), size - 1) if last else size - 1
        if start >= size or start > end:
            raise ValueError("unsatisfiable byte range")
    else:
        suffix = int(last)
        if suffix == 0:
            raise ValueError("empty suffix range")
        start = max(0, size - suffix)
        end = size - 1
    return start, end


class GitHubHandler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    server_version = "SZChatGitHubFixture/1"
    sys_version = ""

    def log_message(self, format, *args):
        pass

    def send_head(self, status, headers):
        self.close_connection = True
        self.send_response(status)
        self.send_header("Connection", "close")
        self.send_header("X-Content-Type-Options", "nosniff")
        for name, value in headers.items():
            self.send_header(name, str(value))
        self.end_headers()

    def empty(self, status, **headers):
        self.send_head(status, {"Content-Length": 0, "Cache-Control": "no-store", **headers})

    def do_GET(self):
        self.route(head_only=False)

    def do_HEAD(self):
        self.route(head_only=True)

    def route(self, head_only):
        path, _, _ = self.path.partition("?")
        parts = path.split("/")
        asset = parts[-1]
        if len(parts) < 3 or asset not in ASSETS:
            return self.empty(404)
        repo = self.server.release_path
        if path == f"{repo}/latest/download/{asset}":
            tag = self.server.latest_tag()
            if not tag:
                return self.empty(404)
            return self.empty(302, Location=f"{repo}/download/{tag}/{asset}")
        tag = parts[-2]
        if not TAG.fullmatch(tag):
            return self.empty(404)
        if path == f"{repo}/download/{tag}/{asset}":
            return self.empty(302, Location=f"/_github_asset/{tag}/{asset}")
        if path != f"/_github_asset/{tag}/{asset}":
            return self.empty(404)
        platform = ASSETS[asset]
        target = self.server.root / tag / asset
        try:
            if not target.is_file():
                return self.empty(404)
            with target.open("rb") as stream:
                if asset.endswith(".json"):
                    self.send_manifest(stream, head_only)
                else:
                    self.send_artifact(stream, os.fstat(stream.fileno()).st_size, platform, asset, head_only)
        except (ConnectionError, TimeoutError):
            pass

    def send_manifest(self, stream, head_only):
        self.send_head(200, {
            "Content-Type": "application/json",
            "Content-Length": os.fstat(stream.fileno()).st_size,
            "Cache-Control": "no-store",
        })
        if not head_only:
            while True:
                chunk = stream.read(CHUNK)
                if not chunk:
                    break
                self.wfile.write(chunk)

    def send_artifact(self, stream, size, platform, filename, head_only):
        etag = f'"{Path(stream.name).parent.name}/{filename}"'
        headers = {
            "Content-Type": {"android-arm64": "application/vnd.android.package-archive", "macos-arm64": "application/zip",
                             "windows-x64": "application/vnd.microsoft.portable-executable",
                             "ios-adhoc": "application/octet-stream"}[platform],
            "Cache-Control": "public, max-age=31536000, immutable, no-transform",
            "Accept-Ranges": "bytes",
            "ETag": etag,
        }
        start, end = 0, size - 1
        status = 200
        requested = self.headers.get("Range")
        # Range applies to GET. HEAD reports the full representation.
        if requested is not None and not head_only and self.headers.get("If-Range", etag) == etag:
            try:
                start, end = parse_range(requested, size)
            except ValueError:
                return self.empty(416, **{"Accept-Ranges": "bytes", "Content-Range": f"bytes */{size}"})
            headers["Content-Range"] = f"bytes {start}-{end}/{size}"
            status = 206
        length = end - start + 1
        headers["Content-Length"] = length
        self.send_head(status, headers)
        if not head_only:
            stream.seek(start)
            while length:
                chunk = stream.read(min(length, CHUNK))
                if not chunk:
                    break
                self.wfile.write(chunk)
                length -= len(chunk)

class GitHubServer(ThreadingHTTPServer):
    daemon_threads = True

    def __init__(self, address, root, repository=DEFAULT_REPOSITORY, latest=None, handler=GitHubHandler):
        if address[0] != "127.0.0.1":
            raise ValueError("the fixture server must listen on 127.0.0.1")
        if not re.fullmatch(r"[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+", repository):
            raise ValueError("repository must be OWNER/REPO")
        if latest is not None and not TAG.fullmatch(latest):
            raise ValueError("invalid release tag")
        self.root = Path(root)
        self.release_path = f"/{repository}/releases"
        self.latest = latest
        super().__init__(address, handler)

    def get_request(self):
        request, address = super().get_request()
        request.settimeout(10)
        return request, address

    def latest_tag(self):
        try:
            with (self.root / "latest-tag").open(encoding="ascii") as stream:
                tag = stream.read(98).strip()
        except FileNotFoundError:
            tag = self.latest
        except (OSError, UnicodeError):
            return None
        return tag if tag and TAG.fullmatch(tag) else None


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", required=True, type=Path)
    parser.add_argument("--port", type=int, default=8086)
    parser.add_argument("--repository", default=DEFAULT_REPOSITORY)
    parser.add_argument("--tag")
    args = parser.parse_args()
    try:
        with GitHubServer(("127.0.0.1", args.port), args.root, args.repository, args.tag) as server:
            server.serve_forever()
    except KeyboardInterrupt:
        pass
    except (ValueError, OSError) as exc:
        parser.exit(1, f"github emulator: {exc}\n")


if __name__ == "__main__":
    main()
