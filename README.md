# PC monitor

A small Windows monitor you open in a browser on your home network. It shows CPU, RAM, disk, GPU and VRAM use, disk and GPU temperatures, and whether external GPUs and USB4 devices stay connected.

One exe of about 330 KB, written in Rust with only the standard library. It needs no administrator rights. While no page is open, it only counts connection drops.

## Use

```powershell
cargo build --release
target\release\pc-monitor.exe
```

It prints the addresses to open. Press Ctrl+C to stop it.

- Another port (default 8088): `pc-monitor.exe --port 9000`
- This PC only: `pc-monitor.exe 127.0.0.1:8088`

**There is no login or encryption:** anyone on the network can open the page. Allow it on private networks only.

## Page

- Time range, cards per row and alert limits are saved in the browser. Empty a limit to get its default back.
- The browser keeps up to an hour of readings and draws the charts. Reloading the page clears them.
- On a disk card, the grey area is busy time (left scale) and the lines are read and write speed (right scale).
- A connection card turns red at the first drop and stays red until 10 minutes pass without one.
- Browsers block notifications on plain http pages; the page explains how to allow them in Chrome.

## Test

Needs Python 3 and Chrome.

```powershell
cargo test
python checks\page_test.py target\release\pc-monitor.exe
```

Run the other `checks\*_test.py` scripts the same way, except `dead_link_test.py`, which takes `name=path\to\pc-monitor.exe`.
