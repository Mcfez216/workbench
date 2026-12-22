# @ID@

A C++20 project. In the workbench: Alt+F9 configures, F9 builds, Ctrl+F9 runs, Ctrl+Shift+D debugs.

From a terminal:

```bash
cmake -S . -B build
cmake --build build
./build/@ID@
```

## Game window

Ctrl+F9 runs it: the first build downloads and builds raylib (a minute; it needs the internet). On Ubuntu it needs: sudo apt install libgl1-mesa-dev libx11-dev libxrandr-dev libxinerama-dev libxcursor-dev libxi-dev libasound2-dev (WSL shows the window through WSLg).
