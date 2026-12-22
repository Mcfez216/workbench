# @ID@

A C++20 project. In the workbench: Alt+F9 configures, F9 builds, Ctrl+F9 runs, F7 runs the tests, Ctrl+Shift+D debugs.

From a terminal:

```bash
cmake -S . -B build
cmake --build build
ctest --test-dir build --output-on-failure
./build/@ID@
```
