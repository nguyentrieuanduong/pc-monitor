"""Tests the start command, the printed addresses and Ctrl+C. Usage: python start_test.py path/to/pc-monitor.exe"""
import ctypes, os, re, socket, subprocess, sys, threading, urllib.request

EXE, PORT = os.path.abspath(sys.argv[1]), 18960
kernel32 = ctypes.WinDLL("kernel32")
kernel32.SetConsoleCtrlHandler(None, False)  # programs inherit "ignore Ctrl+C" from some shells, which would hide the real behaviour


def start(*args):
    hidden = subprocess.STARTUPINFO(dwFlags=subprocess.STARTF_USESHOWWINDOW, wShowWindow=0)
    return subprocess.Popen([EXE, *args], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, encoding="utf-8",
                            creationflags=subprocess.CREATE_NEW_CONSOLE, startupinfo=hidden)


def read_start(process):
    """The printed text up to the empty line that ends it."""
    lines, timer = [], threading.Timer(5, process.kill)
    timer.start()
    for line in process.stdout:
        if not line.strip():
            break
        lines.append(line)
    timer.cancel()
    return "".join(lines)


def press_ctrl_c(process):
    """Sends a real Ctrl+C to the program's own console."""
    kernel32.FreeConsole()
    if not kernel32.AttachConsole(process.pid):
        return False
    kernel32.SetConsoleCtrlHandler(None, True)  # so that this test survives it
    sent = kernel32.GenerateConsoleCtrlEvent(0, 0)
    try:
        process.wait(5)
    except subprocess.TimeoutExpired:
        sent = False
    kernel32.FreeConsole()
    return bool(sent)


def main():
    results, monitor = {}, start("--port", str(PORT))
    try:
        text = read_start(monitor)
        print(text)
        urls = re.findall(r"http://\S+", text)
        results["prints this PC's address and the network address"] = len(urls) == 2 and all(u.endswith(f":{PORT}") for u in urls)
        results["every printed address opens the page"] = bool(urls) and all(b"PC monitor" in urllib.request.urlopen(u, timeout=5).read() for u in urls)
        second = start("--port", str(PORT))
        results["a used port is explained"] = str(PORT) in second.communicate(timeout=5)[0] and second.returncode == 1
        wrong = start("--port", "abc")
        results["a wrong command shows how to use it"] = "Usage" in wrong.communicate(timeout=5)[0] and wrong.returncode != 0
        results["Ctrl+C stops it"] = press_ctrl_c(monitor)
        with socket.socket() as s:
            results["the port is free afterwards"] = s.connect_ex(("127.0.0.1", PORT)) != 0
    finally:
        monitor.kill()
    for name, ok in results.items():
        print("ok  " if ok else "FAIL", name)
    sys.exit(0 if all(results.values()) else 1)


main()
