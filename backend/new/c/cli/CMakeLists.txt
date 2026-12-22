cmake_minimum_required(VERSION 3.16)
project(@ID@ LANGUAGES C)

set(CMAKE_C_STANDARD 17)
set(CMAKE_C_STANDARD_REQUIRED ON)
set(CMAKE_C_EXTENSIONS OFF)
set(CMAKE_EXPORT_COMPILE_COMMANDS ON)   # for clangd and clang-tidy

if(NOT CMAKE_BUILD_TYPE)
    set(CMAKE_BUILD_TYPE Debug)
endif()

# Warnings on everywhere; AddressSanitizer and UBSan in Debug builds
add_compile_options(-Wall -Wextra -Wpedantic -Wshadow -Wstrict-prototypes)
if(CMAKE_BUILD_TYPE STREQUAL "Debug")
    if(CMAKE_SYSTEM_NAME STREQUAL "OpenBSD" OR (MINGW AND CMAKE_C_COMPILER_ID STREQUAL "GNU"))
        # OpenBSD's clang and gcc on Windows have no ASan: UBSan stops the
        # program instead (trap); on OpenBSD the workbench also runs it with
        # MALLOC_OPTIONS=S to check the heap
        add_compile_options(-fsanitize=undefined -fsanitize-trap=undefined -fno-omit-frame-pointer)
        add_link_options(-fsanitize=undefined -fsanitize-trap=undefined)
    else()
        add_compile_options(-fsanitize=address,undefined -fno-omit-frame-pointer)
        add_link_options(-fsanitize=address,undefined)
    endif()
endif()

add_executable(@ID@ src/main.c)
target_link_libraries(@ID@ PRIVATE m)
