"""Tests the cards, charts and settings in headless Chrome. Usage: python cards_test.py path/to/pc-monitor.exe"""
import os, shutil, subprocess, sys, tempfile, time
sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
from one_at_a_time import wait_for_turn
source = open(os.path.join(HERE, "page_test.py"), encoding="utf-8").read()
exec(source[source.index("import base64"):source.index("UNIT =")])  # the Tab class, addresses and server()

SAMPLE = """window.sample = (changes) => ({ cpu: 1, ram: [1, 100], disks: [{ id: 0, read: 0, write: 0, busy: 1, temp: 60 }],
    gpus: [{ name: "Card", load: 1, vram: [1, 100], temp: 29.04 }, { name: "Chip", load: 1, vram: [1, 100], temp: null }],
    devices: [{ name: "Adapter", connected: true, drops: 0, last: null }], ...changes });
  window.row = name => [...document.querySelectorAll("tbody tr")].find(r => r.cells[0].textContent === name);
  window.device = (connected, drops, last) => sample({ devices: [{ name: "Adapter", connected, drops, last }] });
  window.perRow = () => { const c = [...document.querySelectorAll("tbody tr")], top = c[0].getBoundingClientRect().top; return c.filter(r => r.getBoundingClientRect().top === top).length; };
  window.set = (id, value) => { const i = document.querySelector("#" + id); i.value = value; i.dispatchEvent(new Event("change", { bubbles: true })); };
  window.sent = []; window.Notification = class { static permission = "granted"; constructor(t) { sent.push(t); } }; 0"""
STEPS = {
    "GPU temperature is shown": """show(sample()), row("Card temperature").cells[1].textContent === "29.0 °C" """,
    "a GPU without a reading says so": """row("Chip temperature").cells[1].textContent === "n/a" """,
    "disk temperature is shown": """row("Disk 0 temperature").cells[1].textContent === "60.0 °C" """,
    "default limits and times": """["CPU", "RAM", "Disk 0", "Disk 0 temperature", "Card load", "Card VRAM", "Card temperature", "Adapter connection"]
        .map(n => [...row(n).querySelectorAll("input[type=number]")].map(i => i.value).join("/")).join() === "90/5,90/5,95/30,80/30,95/30,96/5,85/10,1/0" """,
    "a limit above 100 degrees is accepted": """(() => { const i = row("Card temperature").querySelector("input"); i.value = 110;
        i.dispatchEvent(new Event("change", { bubbles: true })); return i.value === "110"; })()""",
    "a quiet device is connected without drops": """row("Adapter connection").cells[1].textContent === "Connected" && row("Adapter connection").cells[2].textContent === "no drops in 10 min" """,
    "no drops do not alert": """row("Adapter connection").className === "" && sent.length === 0""",
    "one drop alerts at once": """show(device(false, 1, 1e12)), row("Adapter connection").className === "alert" && document.title.startsWith("(!)")""",
    "a missing device says disconnected": """row("Adapter connection").cells[1].textContent === "Disconnected" """,
    "one clear notification": """show(device(true, 2, 1e12)), sent.join() === "Adapter dropped 1 time in 10 minutes" """,
    "drops and the last time are shown": """row("Adapter connection").cells[2].textContent === `2 drops in 10 min · last ${new Date(1e12).toLocaleTimeString()}` """,
    "missing plug events are not hidden": """show(sample({ devices: null })), row("Device connections").cells[1].textContent === "n/a" """,
    "chart: newest value at the right, highest at the top": """JSON.stringify(segments([[1e6 - 30000, [0]], [1e6 - 29000, [50]], [1e6, [100]]], 1e6, 60000, 100, 0)) === '[["150.0 100.0","155.0 50.0"],["300.0 0.0"]]' """,
    "chart: a missing reading leaves a gap": """JSON.stringify(segments([[1e6 - 4000, [10]], [1e6 - 2000, [null]], [1e6, [10]]], 1e6, 60000, 100, 0)) === '[["280.0 90.0"],["300.0 90.0"]]' """,
    "chart: values above the scale stay inside": """segments([[1e6, [150]]], 1e6, 60000, 100, 0)[0][0] === "300.0 0.0" """,
    "chart: older readings than the chosen time are not drawn": """segments([[1e6 - 80000, [1]], [1e6, [1]]], 1e6, 60000, 100, 0).length === 1""",
    "chart: an hour is kept": """(() => { const h = []; for (let t = 0; t <= 4e6; t += 2000) remember(h, t, [1]); return h.length === 1801 && h[0][0] === 4e5; })()""",
    "chart: speed scales are round and never tiny": """[0, 9, 10, 11, 180, 450, 3100].map(speedScale).join() === "10,10,10,20,200,500,5000" """,
    "every measured card has a chart, connections have none": """show(sample()), !!row("CPU").querySelector("svg .line").getAttribute("d") && !row("Adapter connection").querySelector("svg")""",
    "disk read and write are two lines in one chart": """show(sample({ disks: [{ id: 0, read: 40e6, write: 5e6, busy: 7, temp: 60 }] })),
        row("Disk 0").querySelectorAll("svg .line").length === 2 && [...row("Disk 0").querySelectorAll("svg .line")].every(l => l.getAttribute("d")) &&
        row("Disk 0").cells[1].textContent === "7.0%" && row("Disk 0").cells[2].textContent.includes("read 40.0") && row("Disk 0").cells[2].textContent.includes("write 5.0") """,
    "the disk scale is shown and fits the fastest reading": """row("Disk 0").querySelector(".scale:last-child").textContent.startsWith("50 MB/s")""",
    "disk busy time is an area with its own scale and alert line": """row("Disk 0").querySelector("svg .area").getAttribute("d").includes(" 93.0") &&
        row("Disk 0").querySelector("svg .at").getAttribute("d") === "M0 5.0H300" && row("Disk 0").querySelector(".left").textContent.startsWith("100%") """,
    "the alert line follows the limit": """(() => { const i = row("RAM").querySelector("input"); i.value = 40; i.dispatchEvent(new Event("change", { bubbles: true }));
        return row("RAM").querySelector("svg .at").getAttribute("d") === "M0 60.0H300"; })()""",
    "pointing at a chart shows the value and time": """(() => { const c = row("RAM").querySelector("svg"), b = c.getBoundingClientRect();
        c.dispatchEvent(new PointerEvent("pointermove", { clientX: b.right, clientY: b.top + 5, bubbles: true }));
        const t = document.querySelector("#tip"); return !t.hidden && t.textContent.startsWith("1.0% · ") && t.getBoundingClientRect().right <= innerWidth; })()""",
    "pointing at the disk chart shows busy time and both speeds": """(() => { const c = row("Disk 0").querySelector("svg"), b = c.getBoundingClientRect();
        c.dispatchEvent(new PointerEvent("pointermove", { clientX: b.right, clientY: b.top + 5, bubbles: true }));
        return document.querySelector("#tip").textContent.startsWith("busy 7.0% · read 40.0 · write 5.0 MB/s · "); })()""",
    "leaving the chart hides them": """row("Disk 0").querySelector("svg").dispatchEvent(new PointerEvent("pointerleave")), document.querySelector("#tip").hidden""",
    "one minute and three cards per row by default": """[$("minutes").value, $("columns").value, perRow()].join() === "1,3,3" """,
    "cards per row can be changed": """set("columns", 2), perRow() === 2""",
    "minutes can be changed and older readings appear": """(() => { const r = rows.get("CPU"), points = () => r.chart.querySelector(".line").getAttribute("d").split(/[ML]/).length - 1;
        r.history.splice(0, r.history.length, [lastSeen - 200000, [5]], [lastSeen - 198000, [5]], [lastSeen, [5]]);
        set("minutes", 1); const before = points(); set("minutes", 5); return before === 1 && points() === 3; })()""",
    "bad settings fall back to the defaults": """set("minutes", 0), set("columns", 99), [$("minutes").value, $("columns").value].join() === "1,3" """,
    "settings are saved": """set("minutes", 7), set("columns", 4), localStorage.getItem("view") === '{"minutes":7,"columns":4}' """,
    "an alerting card stands out and keeps its chart": """show(device(true, 1, 1e12)), getComputedStyle(row("Adapter connection").cells[0]).backgroundColor === "rgb(198, 40, 40)" """,
}


def main():
    results, profile = {}, tempfile.mkdtemp(prefix="pc-monitor-test-")
    chrome = subprocess.Popen([
        os.path.join(os.environ["ProgramFiles"], r"Google\Chrome\Application\chrome.exe"), "--headless=new", f"--user-data-dir={profile}",
        f"--remote-debugging-port={DEBUG}", "--no-first-run", "about:blank"], stderr=subprocess.DEVNULL)
    monitor = server()
    try:
        time.sleep(3)
        tab = Tab(LOCAL)
        results["page goes live"] = tab.wait("""document.querySelector("#status")?.textContent.startsWith("Live")""")
        print("this PC's own rows:")
        for text in tab.js("""[...document.querySelectorAll("tbody tr")].map(r => [0, 1, 2].map(i => r.cells[i].textContent).join(" | "))"""):
            print("   ", text)
        tab.js("""for (const [id, v] of [["minutes", 9], ["columns", 2]]) { const i = document.querySelector("#" + id); if (i) { i.value = v; i.dispatchEvent(new Event("change", { bubbles: true })); } } 0""")
        tab.call("Page.reload")
        time.sleep(1)
        results["settings survive a reload"] = tab.wait("""document.querySelector("#minutes")?.value === "9" && document.querySelector("#columns").value === "2" """, 4)
        tab.js("localStorage.clear()")
        tab.call("Page.reload")
        time.sleep(1)
        tab.wait("""document.querySelector("#status")?.textContent.startsWith("Live")""")
        results["wide enough: no sideways scroll at 900 px"] = tab.js("document.documentElement.scrollWidth <= 900 || document.documentElement.scrollWidth <= innerWidth")
        with open(os.path.join(tempfile.gettempdir(), "pc-monitor-cards.png"), "wb") as f:
            f.write(base64.b64decode(tab.call("Page.captureScreenshot")["data"]))
        monitor.kill()  # so that only the made-up samples below arrive
        tab.js(SAMPLE)
        for name, code in STEPS.items():
            try:
                results[name] = tab.js(code)
            except AssertionError as e:
                results[name] = False
                print("   ", name, "->", str(e)[:200].replace("\n", " "))
    finally:
        monitor.kill()
        subprocess.run(["taskkill", "/PID", str(chrome.pid), "/T", "/F"], capture_output=True)
        time.sleep(1)
        shutil.rmtree(profile, ignore_errors=True)
    for name, ok in results.items():
        print("ok  " if ok is True else "FAIL", name)
    sys.exit(0 if all(ok is True for ok in results.values()) else 1)


turn = wait_for_turn()
main()
