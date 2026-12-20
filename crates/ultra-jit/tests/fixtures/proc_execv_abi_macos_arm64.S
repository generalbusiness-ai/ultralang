// Test-only AAPCS64 probe; canonical launch core lives under lib/compiler/.
.text
.p2align 2
.globl _ultra_execv_abi_probe
_ultra_execv_abi_probe:
    stp x29, x30, [sp, #-16]!
    stp x19, x20, [sp, #-16]!
    stp x21, x22, [sp, #-16]!
    stp x23, x24, [sp, #-16]!
    stp x25, x26, [sp, #-16]!
    stp x27, x28, [sp, #-16]!
    sub sp, sp, #32
    stp xzr, xzr, [sp]
    str xzr, [sp, #16]
    mov x2, sp
    mov x3, #0
    mov x19, #101
    mov x20, #102
    mov x21, #103
    mov x22, #104
    mov x23, #105
    mov x24, #106
    mov x25, #107
    mov x26, #108
    mov x27, #109
    mov x28, #110
    bl _ultra_execv_core
    cbnz x0, L_abi_restore
    mov x9, sp
    tst x9, #15
    b.ne L_abi_bad
    cmp x19, #101
    b.ne L_abi_bad
    cmp x20, #102
    b.ne L_abi_bad
    cmp x21, #103
    b.ne L_abi_bad
    cmp x22, #104
    b.ne L_abi_bad
    cmp x23, #105
    b.ne L_abi_bad
    cmp x24, #106
    b.ne L_abi_bad
    cmp x25, #107
    b.ne L_abi_bad
    cmp x26, #108
    b.ne L_abi_bad
    cmp x27, #109
    b.ne L_abi_bad
    cmp x28, #110
    b.ne L_abi_bad
    b L_abi_restore
L_abi_bad:
    mov x0, #-5
L_abi_restore:
    add sp, sp, #32
    ldp x27, x28, [sp], #16
    ldp x25, x26, [sp], #16
    ldp x23, x24, [sp], #16
    ldp x21, x22, [sp], #16
    ldp x19, x20, [sp], #16
    ldp x29, x30, [sp], #16
    ret
