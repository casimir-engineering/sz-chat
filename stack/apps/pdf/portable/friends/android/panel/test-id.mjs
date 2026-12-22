// Standalone Android panel regression test with generated bridge responses.
// Run after build.sh with the path to the built panel directory as the argument.
import assert from "node:assert/strict";
import { readFileSync, existsSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { resolve, dirname } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, "../../../../../..");
const main = dirname(execFileSync("git", ["rev-parse","--path-format=absolute","--git-common-dir"], {cwd:root, encoding:"utf8"}).trim());
const module = "apps/3d/node_modules/playwright/index.mjs";
const { chromium } = await import(pathToFileURL(resolve(existsSync(resolve(root,module)) ? root : main,module)).href);
const fixture = name => JSON.parse(readFileSync(resolve(here,"../../fixtures/snapshots",name+".json"),"utf8"));
const snapshots = {
  settings:fixture("phone-settings-join"), join:fixture("join-idle"),
  list:fixture("devices-list-new-computer"), profile:fixture("devices-profile"),
  code:fixture("join-wrong-code"),
};
const url = pathToFileURL(resolve(process.argv[2],"index.html")).href;
const browser = await chromium.launch({headless:true});
try {
  for (const mode of ["settings","reset","people","peopleJoin"]) {
    const page = await browser.newPage({viewport:{width:350,height:548},hasTouch:true,isMobile:true});
    page.setDefaultTimeout(5000);
    const errors = [];
    page.on("pageerror", err => errors.push(err.message));
    await page.addInitScript(({snapshots,mode}) => {
      const status = {available:true,enabled:true,state:"ready",capabilities:["devices"],strings:{back:"Back",button_label:"Friends"}};
      if (mode !== "reset") snapshots.settings.data.join.action = snapshots.list.data.join.action;
      window.actions = [];
      window.SZFriendsAndroid = {
        settingsJoin(open) { window.joining = open; },
        call(id,method,raw) {
          const args = JSON.parse(raw);
          const reply = value => queueMicrotask(() => window.__szf.done(id,true,JSON.stringify(value)));
          if (method === "join" || method === "status") return reply(status);
          if (method === "scanId") return reply("falcon-amber");
          if (method === "qrImage") {
            if (args.value !== snapshots.settings.data.id.friends_id) throw Error("Unexpected ID");
            return reply("data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=");
          }
          if (method === "send") {
            const {kind,fields} = args;
            if (kind === "subscribe") {
              const snapshot = snapshots[fields.view];
              return reply({reply:{ok:true,result:{subscription:snapshot.subscription}},snapshot});
            }
            if (["reset_friends","join_profile","add_by_id","enter_join_code"].includes(kind))
              window.actions.push({kind,fields});
            if (kind === "join_profile")
              window.__szf.event(JSON.stringify({kind:"snapshot",frame:{...snapshots.code,subscription:snapshots.join.subscription,rev:5}}));
            return reply({reply:{ok:true,result:{}}});
          }
          return reply(null);
        }
      };
    },{snapshots,mode});
    await page.route(url, async route => {
      const profile = mode === "settings" ? 'data-szf-profile-settings="true" ' : '';
      const html = readFileSync(fileURLToPath(url),"utf8").replace("<html ", '<html '+profile+'data-szf-mode="'+(mode.startsWith("people")?"panel":"settings")+'" data-szf-scanner="true" data-szf-qr="true" ');
      await route.fulfill({contentType:"text/html",body:html});
    });
    await page.goto(url);
    const press = name => page.getByRole("button",{name,exact:true}).tap();
    const back = () => page.evaluate(() => window.szfHost.back());
    const actions = () => page.evaluate(() => window.actions);
    if (mode === "settings") {
      await press("Photo, links and devices");
      await page.getByRole("button", {name:"Change picture…"}).waitFor();
      await page.getByText("Your computers", {exact:true}).waitFor();
      assert.equal(await page.locator(".szf-list-page").count(), 0);
      assert.equal(await page.getByPlaceholder("Their ID").count(), 0);
      assert.equal(await back(), "pop");
      await page.locator(".szf-settings").waitFor();
    }
    if (mode === "people") await press("Add by ID");
    if (mode !== "peopleJoin") {
      await press("Show QR");
      await page.locator("dialog[open] img").waitFor();
      assert.equal(await back(),"pop");
    }
    if (mode !== "people") {
      await press("Use my existing profile…");
      if (mode === "reset") {
        await page.getByRole("alertdialog").waitFor();
        assert.equal(await back(),"pop");
        assert.deepEqual(await actions(),[]);
        await press("Use my existing profile…");
        await press("Delete and Continue");
      }
      await page.getByPlaceholder("Friends ID").waitFor();
      if (mode !== "peopleJoin") await page.waitForFunction(() => window.joining === true);
    }
    await press("Scan ID or QR code");
    const input = page.getByPlaceholder(mode === "people" ? "Their ID" : "Friends ID");
    await page.waitForFunction(() => Array.from(document.querySelectorAll("input")).some(e => e.value === "falcon-amber"));
    assert.equal(await input.inputValue(),"falcon-amber");
    assert.deepEqual((await actions()).map(a => a.kind), mode === "reset" ? ["reset_friends"] : []);
    await press(mode === "people" ? "Send request" : "Continue");
    assert.deepEqual((await actions()).at(-1), {kind:mode === "people" ? "add_by_id" : "join_profile",fields:{friends_id:"falcon-amber"}});
    if (mode !== "people") {
      await page.getByPlaceholder("8-digit code").waitFor();
      assert.equal(await page.locator(".szf-scan-id").count(),0);
      assert.equal(await back(),"pop");
      if (mode === "peopleJoin") await page.getByRole("button",{name:"Add by ID"}).waitFor();
      else {
        await page.locator(".szf-settings").waitFor();
        await page.waitForFunction(() => window.joining === false);
      }
      assert.equal(await back(),"close");
    }
    assert.deepEqual(errors,[]);
    await page.close();
    console.log(mode,"passed");
  }
} finally {
  await browser.close();
}
