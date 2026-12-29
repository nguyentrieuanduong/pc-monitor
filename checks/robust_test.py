"""Tests stuck, rude and vanishing browsers.
Usage: python robust_test.py path/to/pc-monitor.exe"""
import ctypes, os, socket, struct, subprocess, sys, threading, time
from ctypes import wintypes
sys.dont_write_bytecode = True
from one_at_a_time import wait_for_turn

EXE, PORT = os.path.abspath(sys.argv[1]), int(os.environ.get("ROBUST_PORT", 18950))
kernel32, psapi = ctypes.WinDLL("kernel32"), ctypes.WinDLL("psapi")


class Memory(ctypes.Structure):
    _fields_ = [("size", wintypes.DWORD), ("faults", wintypes.DWORD)] + [
        (n, ctypes.c_size_t) for n in ("a", "b", "c", "d", "e", "f", "g", "h", "i", "private", "j")]


def private_kb(p):
    m = Memory(size=ctypes.sizeof(Memory))
    assert psapi.GetProcessMemoryInfo(wintypes.HANDLE(int(p._handle)), ctypes.byref(m), m.size)
    return m.private // 1024


def cycles(p):
    v = ctypes.c_uint64()
    kernel32.QueryProcessCycleTime(wintypes.HANDLE(int(p._handle)), ctypes.byref(v))
    return v.value


def connect(send=b""):
    s = socket.create_connection(("127.0.0.1", PORT), 5)
    if send:
        s.sendall(send)
    return s


def reset(s):
    s.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("hh", 1, 0))
    s.close()


def page_seconds():
    start = time.time()
    data = b""
    try:
        s = connect(b"GET / HTTP/1.1\r\nHost: a\r\n\r\n")
        while b"</html>" not in data:
            chunk = s.recv(65536)
            if not chunk:
                break
            data += chunk
        s.close()
        if b" 200 " in data[:20] and b"</html>" in data:
            return time.time() - start
        why = "closed early"
    except OSError as e:
        why = type(e).__name__
    print(f"  page failed after {time.time() - start:.2f} s: {why}, {len(data)} bytes, begins {data[:60]!r}")
    return 99


def main():
    p = subprocess.Popen([EXE, f"127.0.0.1:{PORT}"])
    results, ticks, stop = {}, [], False
    held = []
    GET = b"GET /stream HTTP/1.1\r\nHost: a\r\n\r\n"

    def viewer():
        try:
            s = connect(GET)
            s.settimeout(15)
            while not stop:
                data = s.recv(65536)
                if not data:
                    return
                if b"data:" in data:
                    ticks.append(time.time())
        except OSError:
            pass

    try:
        time.sleep(1)
        threading.Thread(target=viewer, daemon=True).start()
        time.sleep(3)
        before_memory = private_kb(p)
        held += [connect(), connect(b"GET / HTTP/1.1\r\nHos")]
        time.sleep(0.3)
        delay = page_seconds()
        results["silent and half-sent requests do not delay the page"] = delay < 1
        stuck = socket.socket()
        stuck.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 1024)
        stuck.connect(("127.0.0.1", PORT))
        stuck.sendall(GET)
        held.append(stuck)
        for _ in range(10):
            reset(connect(GET))
        results["page works after 10 viewers vanish"] = page_seconds() < 1
        for junk in (b"\x00\xff" * 50 + b"\r\n\r\n", b"a" * 200000, b"GET /../../x HTTP/1.1\r\n\r\n", b"POST / HTTP/1.1\r\nContent-Length: 9\r\n\r\n123456789", b"\r\n\r\n"):
            try:
                connect(junk).close()
            except OSError:
                pass
        results["survives junk and oversized requests"] = p.poll() is None and page_seconds() < 1
        flood = []
        for _ in range(60):
            try:
                flood.append(connect())
            except OSError:
                pass
        time.sleep(3)
        for s in flood:
            s.close()
        time.sleep(1)
        results["page works after a flood of 60 connections"] = page_seconds() < 1
        for _ in range(200):
            try:
                connect(b"GET / HTTP/1.1\r\n\r\n").close()
            except OSError:
                pass
        time.sleep(3)
        gaps = [b - a for a, b in zip(ticks, ticks[1:])]
        results["the first viewer never missed an update"] = len(ticks) > 5 and max(gaps) < 3.2 and time.time() - ticks[-1] < 3.2
        growth = private_kb(p) - before_memory
        results["memory does not pile up"] = growth < 500
        stop = True
        for s in held:
            s.close()
        # Some versions notice a departed viewer only when they next write to it.
        time.sleep(8)
        used = cycles(p)
        time.sleep(3)
        busy = (cycles(p) - used) / 3e6
        results["goes back to sleep when everyone left"] = busy < 0.2 and p.poll() is None
        print(f"page with stuck requests {delay:.2f} s, longest gap {max(gaps, default=99):.1f} s, memory growth {growth} KB, {busy:.2f} million cycles/s afterwards")
    finally:
        p.kill()
    for name, ok in results.items():
        print("ok  " if ok else "FAIL", name)
    sys.exit(0 if all(results.values()) else 1)


turn = None if "ROBUST_PORT" in os.environ else wait_for_turn()
main()
