# Microcapture

A Windows viewer for two USB microscopes.

- **Live feeds** shows both microscopes side by side.
- **Compare** overlays them. Drag the divider, or the slider below, to reveal
  one or the other. It can also split top to bottom, or blend the two.
  **Onion skin** lets the hidden microscope show through the split, from 0% to
  100%. At 50% both are equally visible. Beyond that the hidden one is stronger,
  and the A and B labels change sides to match.

Each microscope has a letter, a color and a name you can edit. The microscopes
report identical names to Windows, so the USB port tells them apart. Settings
belong to the port: a microscope moved to another port appears as a new one.

## Controls

| Action | How |
| --- | --- |
| Zoom, reset zoom | Scroll, double-click |
| Pan | Drag in Live feeds, right-drag in Compare |
| Switch tabs | `1`, `2` |
| Swap A and B | `X` |
| Freeze or resume both | `Space` |
| Save both, or the comparison | `S` |
| Move the divider | Arrow keys |
| Onion skin on or off | `O` in Compare |
| Auto-align | `A` in Compare |
| Pick the color to align by | `C` in Compare |

**Auto-align** lines B up with A by itself, using the pictures at that moment.
It handles any turn, sizes from about half to double, and different lighting,
but not mirror images. It ignores matches that rest only on repeating parts,
such as ruled lines. It says whether fine detail, the general pattern or only
similar shapes lined up, and leaves B alone if it finds none. **Undo** goes back.
If it misses, move B close by hand and try again: it also searches around there.

**Pick color** makes auto-align look only at what has a certain color, for example
ink and not the lines on the paper. Click it, then click that color in either
picture. **Any color** goes back to using everything.

Patterns that repeat or look alike at any turn, such as rings, are the hardest.
Lining up is not proof that two samples are the same.

**Align B** moves, resizes and turns B so it lines up with A. While it is on,
dragging and the arrow keys move B instead of the divider.

**Contrast** applies to both microscopes in both tabs, and to saved pictures.
Click the word to go back to 100%, which leaves pictures as the camera sent
them. It has no effect on auto-align.

Pictures are saved as PNG files in `Pictures\Microcapture` at the camera's full
resolution, without the on-screen zoom. Settings are kept in
`%APPDATA%\Microcapture\settings.json`.

## Building

```powershell
cargo run --release
cargo test --release
cargo test --release -- --ignored --nocapture  # needs both microscopes
```

Close the app before running the hardware test. The GNU Rust toolchain also
needs `dlltool.exe` and `as.exe` on `PATH`, for example from
[w64devkit](https://github.com/skeeto/w64devkit).
