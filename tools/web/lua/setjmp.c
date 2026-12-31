#include "setjmp.h"

void __wasm_setjmp(void *env, unsigned label, void *invocation) {
    jmp_buf *to = env;
    (*to)->invocation = invocation;
    (*to)->label = label;
}

unsigned __wasm_setjmp_test(void *env, void *invocation) {
    jmp_buf *to = env;
    return (*to)->invocation == invocation ? (*to)->label : 0;
}

void __wasm_longjmp(void *env, int value) {
    jmp_buf *to = env;
    (*to)->thrown.env = env;
    (*to)->thrown.value = value ? value : 1;
    __builtin_wasm_throw(1, &(*to)->thrown);
}
