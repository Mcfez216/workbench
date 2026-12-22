#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static void solve(void) {
    int n;
    if (scanf("%d", &n) != 1) return;
    printf("%d\n", n);
}

int main(void) {
    int testCases = 1;
    /* if (scanf("%d", &testCases) != 1) return 0; */
    while (testCases--) solve();
    return 0;
}
