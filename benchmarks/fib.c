#include <stdio.h>

static long long fib(long long n) {
    if (n <= 1) return n;
    return fib(n - 1) + fib(n - 2);
}

int main(void) {
    long long result = fib(35);
    if (result != 9227465) return 1;
    return 0;
}
