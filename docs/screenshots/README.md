# README gallery

Native GUI (`crates/freergb-gui-slint`), 1600 × 1000, dark theme, English. The
devices, fans and sensor readings are **simulated** (`scripts/demo-daemon.py` in
front of `freergbd --no-hardware`). No physical device, driver or sensor was used.

## Refresh

```bash
cargo build --release --locked -p freergb-daemon -p freergb-gui-slint
xvfb-run -a -s "-screen 0 1600x1000x24" bash scripts/capture-native-screenshots.sh
```
