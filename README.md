# Microcapture

A Windows viewer for two USB microscopes.

- **Live feeds** shows both microscopes side by side. **Link zoom** makes them
  zoom and pan together.
- **Compare** overlays them. Drag the divider, or the slider below, to reveal
  one or the other from left to right or top to bottom. **Blend** mixes the two,
  and **Blink** switches back and forth, which makes differences jump out.
  **Onion skin** lets the hidden microscope show through the split, from 0% to
  100%. At 50% both are equally visible. Beyond that the hidden one is stronger,
  and the A and B labels change sides to match.

Each microscope has a letter, a color and a name you can edit. The microscopes
report identical names to Windows, so the USB port tells them apart. Settings
belong to the port: a microscope moved to another port appears as a new one.

The window is light or dark, and starts out light. The moon and sun button at
the top right changes it.

## Controls

Press `F1` in the app for this list.

| Action | How |
| --- | --- |
| Zoom, show the whole picture | Scroll, double-click or `0` |
| Pan | Drag in Live feeds, right-drag in Compare |
| Switch tabs | `1`, `2` |
| Swap A and B | `X` |
| Freeze or resume both | `Space` |
| Save both, or the comparison | `S` |
| Save A and B side by side | `Shift+S` |
| Copy the picture | `Ctrl+C` |
| Measure | `M` |
| Undo, redo | `Ctrl+Z`, `Ctrl+Y` |
| Link zoom | `L` in Live feeds |
| Light or dark, full screen | `T`, `F11` |
| Move the divider | Arrow keys |
| See only A, only B | Hold `Q`, hold `W` in Compare |
| Onion skin on or off | `O` in Compare |
| Blink | `B` in Compare |
| Auto-align | `A` in Compare |
| Pick the color to align by | `C` in Compare |
| Adjust B | `D` in Compare |
| Remove the chosen line | `Delete` while measuring |

**Auto-align** lines B up with A by itself, using the pictures at that moment.
It handles any turn, sizes from about half to double, and different lighting,
but not mirror images. It ignores matches that rest only on repeating parts,
such as ruled lines. It says whether fine detail, the general pattern or only
similar shapes lined up, and leaves B alone if it finds none. **Undo** goes back.
If it misses, move B close with **Adjust** and try again: it also searches around
there. **Blink** in the message flips between the two to check the result by eye.

**Pick color** makes auto-align look only at what has a certain color, for example
ink and not the lines on the paper. Click it, then click that color in either
picture. Everything that would count is tinted while you choose. The cross next
to the color goes back to using everything. Afterwards that color lights up in both
pictures for a moment, to show how well it meets.

Patterns that repeat or look alike at any turn, such as rings, are the hardest.
Lining up is not proof that two samples are the same.

**Adjust** puts handles on B. Drag it to move it, a corner to resize it
and the round handle to turn it. `Ctrl` and scroll resizes, `Shift` and scroll
turns, and the arrow keys nudge by a pixel, or ten with `Shift`.

**Measure** shows how long something is after dragging across it. Each drag adds a
line. Drag an end to correct it, and click a length to choose its line, which the
cross next to it removes. Undo works for lines too. They stay in view and on saved
pictures when you are done, unless you turn off the eye.

The microscopes do not report their magnification, so lengths are in pixels at
first. Measure something you know, such as a millimeter on a ruler, type its real
length and press Enter. Lengths are then real and a scale bar appears, also in
saved pictures. `500 µm` and `2 cm` work too. **Use for both** gives the other
microscope the same scale. Set it again after changing the magnification.

**A saved picture** in a microscope's `···` menu shows a picture from disk in its
place, to compare with an earlier one. Dropping a picture on the left
half of the window shows it as A, on the right half as B. The play button above
it goes back to the microscope, and so does **Undo**, with the alignment from before.

**Contrast** applies to both microscopes in both tabs, and to saved pictures.
Click its symbol to go back to 100%, which leaves pictures as the camera sent
them. It has no effect on auto-align.

Pictures are saved as PNG files in `Pictures\Microcapture` at the camera's full
resolution, without the on-screen zoom. A strip below them has the names, the date,
the scale and how they were made. It can be turned off in the menu next to **Save**,
and is left out when the app opens the picture again. Settings are kept in `%APPDATA%\Microcapture`.

## Building

```powershell
cargo run --release
cargo test --release
cargo test --release -- --ignored --nocapture  # needs both microscopes
```

Close the app before running the hardware test. The GNU Rust toolchain also
needs `dlltool.exe` and `as.exe` on `PATH`, for example from
[w64devkit](https://github.com/skeeto/w64devkit).
