/* Lua leaves a script that failed with longjmp. The compiler turns it into a WebAssembly
   exception and needs these three, which Debian's C library for the web does not have. */
#pragma once
typedef struct { void *invocation; unsigned label; struct { void *env; int value; } thrown; long long spare[2]; } jmp_buf[1];
int setjmp(jmp_buf) __attribute__((returns_twice));
_Noreturn void longjmp(jmp_buf, int);
#define setjmp setjmp
#define _setjmp setjmp
#define _longjmp longjmp
