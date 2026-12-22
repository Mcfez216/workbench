cmake_minimum_required(VERSION 3.16)
project(@ID@ LANGUAGES C)

set(CMAKE_C_STANDARD 17)
set(CMAKE_C_STANDARD_REQUIRED ON)
set(CMAKE_C_EXTENSIONS OFF)
set(CMAKE_EXPORT_COMPILE_COMMANDS ON)   # for clangd and clang-tidy

if(NOT CMAKE_BUILD_TYPE)
    set(CMAKE_BUILD_TYPE Release)   # benchmarks are only meaningful optimised
endif()

# Warnings on everywhere. No sanitizers here: a benchmark would measure them.
add_compile_options(-Wall -Wextra -Wpedantic -Wshadow -Wstrict-prototypes)

add_executable(@ID@ src/main.c)
target_link_libraries(@ID@ PRIVATE m)
