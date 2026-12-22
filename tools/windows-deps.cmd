@echo off
setlocal
if not defined W exit /b 1
if not exist "%W%\x265_4.1\source\CMakeLists.txt" exit /b 1
cmake -S "%W%\x265_4.1\source" -B "%W%\xbuild" -G Ninja -DCMAKE_POLICY_VERSION_MINIMUM=3.5 -DCMAKE_BUILD_TYPE=Release -DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded -DSTATIC_LINK_CRT=ON -DENABLE_CLI=OFF -DENABLE_SHARED=OFF -DENABLE_ASSEMBLY=ON -DENABLE_LIBVMAF=OFF || exit /b 1
cmake --build "%W%\xbuild" --target x265-static || exit /b 1
pushd "%~dp0..\client\src-tauri" || exit /b 1
cl /utf-8 /MT /O2 windows\ConsoleDisplay.c /Fe:ConsoleDisplay.exe user32.lib kernel32.lib || exit /b 1
popd
