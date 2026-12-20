// Relocation-free Darwin ARM64 launch core. Public adapters supply a live UVec
// {data,len,cap} of flat (pointer,length) pairs and envp in internal x3.
// Parent snapshots every string before SYS_posix_spawn. Kernel spawn reports
// exec errors synchronously and internally reaps failures; no pipe or fork-child
// userspace exists. Source: apple-oss-distributions/xnu bsd/kern/kern_exec.c.
.text
.p2align 2
.globl _ultra_execv_core
.globl _ultra_execv_core_end
_ultra_execv_core:
    stp x29, x30, [sp, #-16]!
    stp x19, x20, [sp, #-16]!
    stp x21, x22, [sp, #-16]!
    stp x23, x24, [sp, #-16]!
    stp x25, x26, [sp, #-16]!
    stp x27, x28, [sp, #-16]!
    sub sp, sp, #64
    mov x29, sp
    stp xzr, xzr, [sp]
    mov x19, x0
    mov x20, x1
    mov x21, x2
    mov x22, x3
    mov x23, #0
    cbz x19, L_invalid
    cmp x20, #0
    b.le L_invalid
    cbz x21, L_invalid
    ldp x9, x10, [x21]
    ldr x11, [x21, #16]
    cmp x10, x11
    b.hi L_invalid
    tbnz x10, #0, L_invalid
    cmp x10, #8192
    b.hi L_too_big
    cbz x10, L_header_ok
    cbz x9, L_invalid
L_header_ok:
    str x10, [sp, #32]
    mov x21, x9
    // 1 MiB private mapping: argv (4098 slots), envp (4097 slots), strings.
    // Kernel execve independently enforces ARG_MAX. Every allocation is unmapped.
    mov x0, #0
    mov x1, #0x100000
    mov x2, #3
    mov x3, #0x1002
    mov x4, #-1
    mov x5, #0
    mov x16, #197
    svc #0x80
    b.cs L_errno
    mov x23, x0
    add x24, x23, #17, lsl #12
    mov x0, x19
    mov x1, x20
    bl L_copy_span
    tbnz x0, #63, L_set_result
    str x0, [x23]
    mov x19, #0
    ldr x20, [sp, #32]
L_argv:
    cmp x19, x20
    b.eq L_argv_end
    ldp x0, x1, [x21], #16
    bl L_copy_span
    tbnz x0, #63, L_set_result
    lsr x9, x19, #1
    add x9, x9, #1
    str x0, [x23, x9, lsl #3]
    add x19, x19, #2
    b L_argv
L_argv_end:
    lsr x9, x20, #1
    add x9, x9, #1
    str xzr, [x23, x9, lsl #3]
    add x21, x23, #8, lsl #12
    add x21, x21, #16
    str x21, [sp, #40]
    mov x19, #0
    cbz x22, L_env_end
L_env:
    ldr x0, [x22], #8
    cbz x0, L_env_end
    cmp x19, #4096
    b.hs L_too_big
    mov x1, #0
L_env_len:
    cmp x1, #0x100000
    b.hs L_too_big
    ldrb w9, [x0, x1]
    cbz w9, L_env_copy
    add x1, x1, #1
    b L_env_len
L_env_copy:
    bl L_copy_span
    tbnz x0, #63, L_set_result
    str x0, [x21, x19, lsl #3]
    add x19, x19, #1
    b L_env
L_env_end:
    str xzr, [x21, x19, lsl #3]
    // Darwin SYS_posix_spawn(pid*, path, NULL descriptor, argv, envp).
    // NULL descriptor means default inheritance, not spawnp/PATH or shell.
    add x0, sp, #16
    ldr x1, [x23]
    mov x2, #0
    mov x3, x23
    ldr x4, [sp, #40]
    mov x16, #244
    svc #0x80
    b.cs L_errno
    // Fail closed on a nonzero syscall result as well as carry errors.
    cbnz x0, L_errno
    ldr w27, [sp, #16]
    cmp w27, #0
    b.le L_io_error
L_wait:
    mov x0, x27
    add x1, sp, #24
    mov x2, #0
    mov x3, #0
    mov x16, #400
    svc #0x80
    b.cc L_wait_ok
    cmp x0, #4
    b.eq L_wait
    b L_errno
L_wait_ok:
    cmp x0, x27
    b.ne L_io_error
    ldr w9, [sp, #24]
    and x10, x9, #0x7f
    cbnz x10, L_signal
    ubfx x0, x9, #8, #8
    b L_set_result
L_signal:
    cmp x10, #0x7f
    b.eq L_io_error
    add x0, x10, #128
    b L_set_result
L_invalid:
    mov x0, #-22
    b L_set_result
L_too_big:
    mov x0, #-7
    b L_set_result
L_io_error:
    mov x0, #-5
    b L_set_result
L_errno:
    neg x0, x0
L_set_result:
    str x0, [sp]
    cbz x23, L_return
    mov x0, x23
    mov x1, #0x100000
    mov x16, #73
    svc #0x80
    b.cc L_return
    // Cleanup failures never become nonnegative child statuses.
    neg x0, x0
    str x0, [sp]
L_return:
    ldr x0, [sp]
    add sp, sp, #64
    ldp x27, x28, [sp], #16
    ldp x25, x26, [sp], #16
    ldp x23, x24, [sp], #16
    ldp x21, x22, [sp], #16
    ldp x19, x20, [sp], #16
    ldp x29, x30, [sp], #16
    ret
// Parent-only span parser/copy. Empty arguments are valid, embedded NUL is not.
L_copy_span:
    cmp x1, #0
    b.lt L_copy_invalid
    cmp x1, #0x100000
    b.hi L_copy_big
    cbz x1, L_copy_bounds
    cbz x0, L_copy_invalid
L_copy_bounds:
    adds x12, x0, x1
    b.cs L_copy_invalid
    sub x9, x24, x23
    add x9, x9, x1
    add x9, x9, #1
    cmp x9, #0x100000
    b.hi L_copy_big
    mov x10, #0
L_copy_loop:
    cmp x10, x1
    b.eq L_copy_end
    ldrb w11, [x0, x10]
    cbz w11, L_copy_invalid
    strb w11, [x24, x10]
    add x10, x10, #1
    b L_copy_loop
L_copy_end:
    strb wzr, [x24, x1]
    mov x0, x24
    add x24, x24, x1
    add x24, x24, #1
    ret
L_copy_invalid:
    mov x0, #-22
    ret
L_copy_big:
    mov x0, #-7
    ret
_ultra_execv_core_end:
