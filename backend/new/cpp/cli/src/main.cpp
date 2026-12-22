// @ID@: a command-line tool. Prints files (or standard input), with
// options. A starting point: change what it does to each line.
//
//   @ID@ [-n] [-u] [FILE...]
//     -n   number the lines
//     -u   capitals
//     -h   help;  --version  the version
//
// Errors go to standard error, with exit code 1 (a file that can't be read)
// or 2 (a wrong option), like the tools you already use.
#include <algorithm>
#include <cctype>
#include <fstream>
#include <iomanip>
#include <iostream>
#include <string>
#include <vector>

struct Options {
    bool numberLines = false;
    bool upper = false;
    std::vector<std::string> files;
};

void usage(std::ostream& to)
{
    to << "usage: @ID@ [-n] [-u] [FILE...]\n  -n  number the lines\n  -u  capitals\n";
}

void process(std::istream& in, const Options& o)
{
    std::string line;
    long n = 0;
    while (std::getline(in, line)) {
        if (o.upper) std::transform(line.begin(), line.end(), line.begin(), [](unsigned char c) { return static_cast<char>(std::toupper(c)); });
        if (o.numberLines) std::cout << std::setw(6) << ++n << "  ";
        std::cout << line << '\n';
    }
}

int main(int argc, char** argv)
{
    Options o;
    std::vector<std::string> args(argv + 1, argv + argc);
    std::size_t i = 0;
    for (; i < args.size() && args[i].size() > 1 && args[i][0] == '-'; ++i) {
        if (args[i] == "--help") { usage(std::cout); return 0; }
        if (args[i] == "--version") { std::cout << "@ID@ 0.1.0\n"; return 0; }
        for (char c : args[i].substr(1)) {
            if (c == 'n') o.numberLines = true;
            else if (c == 'u') o.upper = true;
            else if (c == 'h') { usage(std::cout); return 0; }
            else { std::cerr << "@ID@: unknown option -" << c << '\n'; usage(std::cerr); return 2; }
        }
    }
    o.files.assign(args.begin() + static_cast<long>(i), args.end());
    if (o.files.empty()) { process(std::cin, o); return 0; }
    int status = 0;
    for (const auto& name : o.files) {
        std::ifstream in(name);
        if (!in) { std::cerr << "@ID@: " << name << ": can't open it\n"; status = 1; continue; }
        process(in, o);
    }
    return status;
}
