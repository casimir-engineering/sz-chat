"""Pass this test AVD's own Nearby records to the simulator. No LAN browser or public listener."""

import base64
import json
import re


class LocalServices:
    def __init__(self, phone, base):
        self.phone = phone
        self.base = base
        self.ports = {}
        self.records = None
        self.seen = {}
        self.reverse = {}
        self.hosts = None

    def refresh(self):
        state = self.phone.shell("dumpsys servicediscovery")
        active = set(re.findall(r"Advertiser: serviceFullName=([a-z0-9]{16})\._szfriends\._tcp,", state))
        registered = re.findall(
            r"\[MdnsAdvertiser\] Adding service name: ([a-z0-9]{16}), type: _szfriends\._tcp,"
            r"[^\n]*?port: (\d+),[^\n]*?txtRecord: \{([^}]+)\}", state)
        for name, port, fields in reversed(registered):
            if name in active:
                self.seen[name] = (port, fields)
        records = []
        for name in sorted(active):
            if name not in self.seen:
                continue
            port, fields = self.seen[name]
            if port not in self.ports:
                bound = self.phone.adb("forward", "tcp:0", f"tcp:{int(port)}")
                self.ports[port] = int(bound)
            # ADB forwards TCP only. Never advertise the unreachable QUIC listener.
            txt = []
            for field in fields.split(", "):
                key, separator, value = field.partition("=")
                if separator and key != "q":
                    txt.append([key, value.encode().hex()])
            records.append(dict(name=name, txt=txt, port=self.ports[port]))
        if records != self.records:
            temp = self.base / "interop-services-new"
            temp.write_text(json.dumps(records))
            temp.replace(self.base / "interop-services")
            self.records = records
        hostfile = self.base / "interop-host-services"
        if not hostfile.exists():
            return False
        hosts = []
        for record in json.loads(hostfile.read_text()):
            port = int(record["port"])
            if not (1024 <= port <= 65535 and re.fullmatch("[0-9a-f]{16}", record["name"])):
                raise ValueError("Invalid simulator record")
            if port not in self.reverse:
                remote = self.phone.adb("reverse", "tcp:0", f"tcp:{port}")
                self.reverse[port] = int(remote)
            txt = [[key, value.encode().hex()] for key, value in record["txt"] if key != "q"]
            hosts.append(dict(name=record["name"], port=self.reverse[port], txt=txt))
        if hosts != self.hosts:
            if not self.announce(hosts):
                return False
            self.hosts = hosts
        return bool(hosts and records)

    def announce(self, hosts):
        raw = json.dumps(hosts, separators=(",", ":")).encode()
        payload = base64.urlsafe_b64encode(raw).decode().rstrip("=")
        response = self.phone.shell(
            "am broadcast -n app.shenzhen.messenger/org.telegram.friends.InteropReceiver --es records " + payload)
        if "result=2" in response:
            return False
        if "result=1" not in response:
            raise RuntimeError("Android debug receiver rejected the simulator records")
        return True

    def close(self):
        if self.hosts:
            self.announce([])
        (self.base / "interop-services").write_text("[]")
        for bound in self.reverse.values():
            self.phone.adb("reverse", "--remove", f"tcp:{bound}")
        self.reverse.clear()
        for bound in self.ports.values():
            self.phone.adb("forward", "--remove", f"tcp:{bound}")
        self.ports.clear()
