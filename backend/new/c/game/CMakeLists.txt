cmake_minimum_required(VERSION 3.16)
project(@ID@ LANGUAGES C)

set(CMAKE_C_STANDARD 17)
set(CMAKE_C_STANDARD_REQUIRED ON)
set(CMAKE_C_EXTENSIONS OFF)
set(CMAKE_EXPORT_COMPILE_COMMANDS ON)   # for clangd and clang-tidy

if(NOT CMAKE_BUILD_TYPE)
    set(CMAKE_BUILD_TYPE Debug)
endif()

# Warnings on everywhere. No sanitizers here: the graphics driver's memory confuses LeakSanitizer.
add_compile_options(-Wall -Wextra -Wshadow)

add_executable(@ID@ src/main.c)
target_link_libraries(@ID@ PRIVATE m)

@LIBRARY raylib@
