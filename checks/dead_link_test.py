"""The connection goes silent without closing, as after sleep or a Wi-Fi drop.
Does the page come back by itself? Usage: python dead_link_test.py name=path.exe ..."""
import os, shutil, socket, subprocess, sys, tempfile, threading, time
sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
source = open(os.path.join(HERE, "page_test.py"), encoding="utf-8").read()
source = source[source.index("import base64"):source.index("def server():")]
sys.argv, targets = [sys.argv[0], "unused"], [a.split("=", 1) for a in sys.argv[1:]]
exec(source)  # the Tab class and its imports
DEBUG = 18801


class Link:
    """Forwards to the monitor. After cut(), old connections stay open but carry nothing more."""

    def __init__(self, port, target):
        self.target, self.age = target, 0
        self.listener = socket.create_server(("127.0.0.1", port))
        threading.Thread(target=self.accept, daemon=True).start()

    def accept(self):
        while True:
            a = self.listener.accept()[0]
            b = socket.create_connection(("127.0.0.1", self.target))
            for x, y in ((a, b), (b, a)):
                threading.Thread(target=self.pump, args=(x, y, self.age), daemon=True).start()

    def pump(self, x, y, age):
        try:
            while True:
                data = x.recv(65536)
                if age != self.age:
                    time.sleep(120)
                if not data:
                    y.shutdown(socket.SHUT_WR)
                    return
                y.sendall(data)
        except OSError:
            pass

    def cut(self):
        self.age += 1


profile = tempfile.mkdtemp(prefix="dead-link-")
chrome = subprocess.Popen([os.path.join(os.environ["ProgramFiles"], r"Google\Chrome\Application\chrome.exe"), "--headless=new",
    f"--user-data-dir={profile}", f"--remote-debugging-port={DEBUG}", "--no-first-run", "about:blank"], stderr=subprocess.DEVNULL)
monitors = []
try:
    time.sleep(3)
    tabs = []
    for i, (name, exe) in enumerate(targets):
        monitors.append(subprocess.Popen([os.path.abspath(exe), f"127.0.0.1:{18820 + i}"]))
        link = Link(18830 + i, 18820 + i)
        time.sleep(0.5)
        tabs.append((name, link, Tab(f"http://127.0.0.1:{18830 + i}")))
    LIVE = """document.querySelector("#status")?.textContent.startsWith("Live") === true && document.body.className === "" """
    print("live at first:", {n: t.wait(LIVE) for n, _, t in tabs})
    for _, link, _ in tabs:
        link.cut()
    start, back, offline = time.time(), {}, {}
    while time.time() - start < 45 and len(back) < len(tabs):
        for name, _, tab in tabs:
            live = tab.js(LIVE)
            if not live:
                offline.setdefault(name, round(time.time() - start, 1))
            elif name in offline:
                back.setdefault(name, round(time.time() - start, 1))
        time.sleep(0.25)
    for name, _, _ in tabs:
        print(f"{name}: shows offline after {offline.get(name, 'never')} s, live again after {back.get(name, 'never (45 s)')}")
finally:
    for m in monitors:
        m.kill()
    subprocess.run(["taskkill", "/PID", str(chrome.pid), "/T", "/F"], capture_output=True)
    time.sleep(1)
    shutil.rmtree(profile, ignore_errors=True)
