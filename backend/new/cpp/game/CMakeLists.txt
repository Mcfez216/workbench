cmake_minimum_required(VERSION 3.16)
project(@ID@ LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)
set(CMAKE_EXPORT_COMPILE_COMMANDS ON)   # for clangd and clang-tidy

if(NOT CMAKE_BUILD_TYPE)
    set(CMAKE_BUILD_TYPE Debug)
endif()

# Warnings on everywhere. No sanitizers here: the graphics driver's memory confuses LeakSanitizer.
add_compile_options(-Wall -Wextra -Wshadow)

add_executable(@ID@ src/main.cpp)

@LIBRARY raylib@
