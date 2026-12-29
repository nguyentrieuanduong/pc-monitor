"""Tests the page in headless Chrome. Usage: python page_test.py path/to/pc-monitor.exe"""
from one_at_a_time import wait_for_turn
import base64, json, os, shutil, socket, struct, subprocess, sys, tempfile, time, urllib.request

EXE = os.path.abspath(sys.argv[1])
PORT, DEBUG = 18800, 18801
LOCAL, PLAIN, ALLOWED = (f"http://{h}:{PORT}" for h in ("127.0.0.1", "plain.test", "allowed.test"))


class Tab:
    """The few bits of the DevTools protocol this test needs."""

    def __init__(self, url):
        request = urllib.request.Request(f"http://127.0.0.1:{DEBUG}/json/new?{url}", method="PUT")
        path = json.load(urllib.request.urlopen(request))["webSocketDebuggerUrl"].split(str(DEBUG), 1)[1]
        self.sock, self.last_id = socket.create_connection(("127.0.0.1", DEBUG), 20), 0
        key = base64.b64encode(os.urandom(16)).decode()
        self.sock.sendall(f"GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{DEBUG}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
                          f"Sec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n".encode())
        self.file = self.sock.makefile("rb")
        while self.file.readline() != b"\r\n":
            pass

    def call(self, method, **params):
        self.last_id += 1
        data = json.dumps({"id": self.last_id, "method": method, "params": params}).encode()
        self.sock.sendall(struct.pack("!BBH4x", 0x81, 0xFE, len(data)) + data)
        while True:
            size = self.file.read(2)[1]
            if size > 125:
                size = int.from_bytes(self.file.read(2 if size == 126 else 8), "big")
            reply = json.loads(self.file.read(size))
            if reply.get("id") == self.last_id:
                assert "error" not in reply, reply
                return reply["result"]

    def js(self, code):
        result = self.call("Runtime.evaluate", expression=code, returnByValue=True, awaitPromise=True)
        assert "exceptionDetails" not in result, result
        return result["result"].get("value")

    def wait(self, code, seconds=8):
        end = time.time() + seconds
        while time.time() < end:
            if self.js(code):
                return True
            time.sleep(0.1)
        return False


def server():
    return subprocess.Popen([EXE, f"127.0.0.1:{PORT}"])


UNIT = """(() => {
  const run = (limit, seconds, points) => { let a = { at: 0, high: false, since: 0, on: false };
    return points.map(([t, v]) => (a = nextAlert(a, v, limit, seconds, 1e6 + t * 1000)).on ? 1 : 0).join(""); };
  return {
    "waits for the full time": run(90, 4, [[0, 95], [2, 95], [4, 95]]) === "001",
    "zero seconds alerts at once": run(90, 0, [[0, 90]]) === "1",
    "a short dip restarts the wait": run(90, 4, [[0, 95], [2, 10], [4, 95], [6, 95], [8, 95]]) === "00001",
    "hovering does not alert twice": run(90, 0, [[0, 95], [2, 10], [4, 95], [6, 10], [8, 10]]) === "11111",
    "clears after ten calm seconds": run(90, 0, [[0, 95], [2, 1], [4, 1], [6, 1], [8, 1], [10, 1], [12, 1]]) === "1111110",
    "a long gap does not count as high": run(90, 30, [[0, 95], [60, 95], [62, 95]]) === "000",
    "missing readings never alert": run(1, 0, [[0, null]]) === "0",
  }; })()"""
ROW = """[...document.querySelectorAll("tbody tr")].find(r => r.cells[0].textContent === "RAM")"""
FIRED = f"""{ROW}?.className === "alert" && document.title.startsWith("(!)")"""


def set_ram_limit(tab, limit, seconds):
    tab.js(f"""(() => {{ const i = {ROW}.querySelectorAll("input"); i[0].value = {limit}; i[1].value = {seconds};
        i[0].dispatchEvent(new Event("change", {{ bubbles: true }})); }})()""")


def main():
    results = {}
    profile = tempfile.mkdtemp(prefix="pc-monitor-test-")
    chrome = subprocess.Popen([
        os.path.join(os.environ["ProgramFiles"], r"Google\Chrome\Application\chrome.exe"), "--headless=new", f"--user-data-dir={profile}",
        f"--remote-debugging-port={DEBUG}", "--no-first-run", "--host-resolver-rules=MAP *.test 127.0.0.1",
        f"--unsafely-treat-insecure-origin-as-secure={ALLOWED}", "about:blank"], stderr=subprocess.DEVNULL)
    monitor = server()
    try:
        time.sleep(3)
        tab = Tab(LOCAL)
        results["page goes live"] = tab.wait("""document.querySelector("#status")?.textContent.startsWith("Live")""")
        results.update(tab.js(UNIT))
        results["GPU rows are shown"] = tab.js("""document.body.textContent.includes("VRAM")""")
        tab.call("Browser.grantPermissions", permissions=["notifications"], origin=LOCAL)
        tab.js("""window.sent = []; window.Notification = class extends Notification { constructor(t, o) { super(t, o); sent.push(t); } }; 0""")
        set_ram_limit(tab, 1, 0)
        results["high usage turns the row red"] = tab.wait(FIRED)
        time.sleep(5)
        results["one notification, not one per update"] = tab.js("""sent.filter(t => t.startsWith("RAM at ")).length""") == 1
        set_ram_limit(tab, "'abc'", -5)
        results["bad limits fall back to defaults"] = tab.js(f"""[...{ROW}.querySelectorAll("input")].slice(0, 2).map(i => i.value).join()""") == "90,5"
        set_ram_limit(tab, 77, 9)
        tab.call("Page.reload")
        time.sleep(1)
        results["limits survive a reload"] = tab.wait(f"""{ROW}?.querySelector("input").value === "77" """)
        monitor.kill()
        results["shows OFFLINE when the PC stops"] = tab.wait("""document.title.startsWith("OFFLINE") && document.body.className === "offline" """)
        monitor = server()
        results["reconnects by itself"] = tab.wait("""document.body.className === "" && document.title === "PC monitor" """, 15)
        plain, allowed = Tab(PLAIN), Tab(ALLOWED)
        results["plain http explains the Chrome setting"] = plain.wait(f"""document.querySelector("#hint")?.textContent.includes("{PLAIN}")""")
        allowed.wait("""document.querySelector("#status")?.textContent.startsWith("Live")""")
        results["the Chrome setting makes notifications available"] = allowed.js("""isSecureContext && Notification.permission !== undefined""")
        allowed.call("Browser.grantPermissions", permissions=["notifications"], origin=ALLOWED)
        results["notification can be sent over http with it"] = allowed.js(
            """new Promise(r => { const n = new Notification("test"); n.onshow = () => r(true); n.onerror = () => r(false); setTimeout(() => r("timeout"), 4000); })""") is True
        results["wide enough: no sideways scroll at 900 px"] = tab.js("document.documentElement.scrollWidth <= innerWidth")
        shot = tab.call("Page.captureScreenshot")["data"]
        with open(os.path.join(tempfile.gettempdir(), "pc-monitor-page.png"), "wb") as f:
            f.write(base64.b64decode(shot))
    finally:
        monitor.kill()
        subprocess.run(["taskkill", "/PID", str(chrome.pid), "/T", "/F"], capture_output=True)
        time.sleep(1)
        shutil.rmtree(profile, ignore_errors=True)
    for name, ok in results.items():
        print("ok  " if ok else "FAIL", name)
    sys.exit(0 if all(results.values()) else 1)


turn = wait_for_turn()
main()
