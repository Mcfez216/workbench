# @ID@: built with make. F9 runs make, Ctrl+F9 runs build/@ID@, F7 runs make test.
#
# How make works: each rule is "target: what it needs", then the commands
# (each indented with a TAB, not spaces) that make the target. make only
# rebuilds a target when something it needs is newer than it.

CXX      = g++
CXXFLAGS  = -std=c++20 -Wall -Wextra -g -O0 -Iinclude -MMD -MP
# AddressSanitizer and UBSan, as in the course (take these two lines out for
# Valgrind, or for gcc on Windows, which has no sanitizer runtime)
CXXFLAGS += -fsanitize=address,undefined -fno-omit-frame-pointer
LDFLAGS += -fsanitize=address,undefined

SRC = $(wildcard src/*.cpp)
OBJ = $(SRC:src/%.cpp=build/%.o)
BIN = build/@ID@

# the first rule is what plain "make" builds
all: $(BIN)

# link: the program needs every object file
$(BIN): $(OBJ)
	$(CXX) $(LDFLAGS) -o $@ $^

# compile: each .o comes from its .cpp ($< is the source, $@ the target);
# -MMD writes a .d file listing the headers it used, so editing a header
# rebuilds what includes it
build/%.o: src/%.cpp | build
	$(CXX) $(CXXFLAGS) -c -o $@ $<

build:
	mkdir -p build

run: $(BIN)
	./$(BIN)

# a tiny test: the program must say hello
test: $(BIN)
	@./$(BIN) | grep -q "Hello" && echo "test passed" || (echo "test failed"; exit 1)

clean:
	rm -rf build

-include $(OBJ:.o=.d)

# these are names of jobs, not files
.PHONY: all run test clean
