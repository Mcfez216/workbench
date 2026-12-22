/* @ID@: a command-line tool. Prints files (or standard input), with
   options. A starting point: change what it does to each line.

     @ID@ [-n] [-u] [FILE...]
       -n   number the lines
       -u   capitals
       -h   help;  --version  the version

   Errors go to standard error, with exit code 1 (a file that can't be
   read) or 2 (a wrong option), like the tools you already use. */
#include <ctype.h>
#include <stdio.h>
#include <string.h>

static int number_lines = 0, upper = 0;

static void usage(FILE *to)
{
    fprintf(to, "usage: @ID@ [-n] [-u] [FILE...]\n"
                "  -n  number the lines\n"
                "  -u  capitals\n");
}

static void process(FILE *in)
{
    char line[4096];
    long n = 0;
    while (fgets(line, sizeof line, in)) {
        if (upper)
            for (char *p = line; *p; p++)
                *p = (char)toupper((unsigned char)*p);
        if (number_lines)
            printf("%6ld  ", ++n);
        fputs(line, stdout);
    }
}

int main(int argc, char **argv)
{
    int i = 1;
    for (; i < argc && argv[i][0] == '-' && argv[i][1]; i++) {
        if (strcmp(argv[i], "--help") == 0) { usage(stdout); return 0; }
        if (strcmp(argv[i], "--version") == 0) { puts("@ID@ 0.1.0"); return 0; }
        for (const char *p = argv[i] + 1; *p; p++) {
            if (*p == 'n') number_lines = 1;
            else if (*p == 'u') upper = 1;
            else if (*p == 'h') { usage(stdout); return 0; }
            else { fprintf(stderr, "@ID@: unknown option -%c\n", *p); usage(stderr); return 2; }
        }
    }
    if (i == argc) {
        process(stdin);
        return 0;
    }
    int status = 0;
    for (; i < argc; i++) {
        FILE *f = fopen(argv[i], "r");
        if (!f) { fprintf(stderr, "@ID@: %s: can't open it\n", argv[i]); status = 1; continue; }
        process(f);
        fclose(f);
    }
    return status;
}
