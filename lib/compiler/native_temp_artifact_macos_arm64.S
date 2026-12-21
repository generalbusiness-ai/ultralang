// Experimental cooperative workspace core, Darwin 25.5 ARM64 (RFD0017).
// Internal ABI: x0..x3 public args, x4 backend-private state cell, x5 operation.
// Cell: lock@0, arena@8, creator PID@16, optional host finish callback@24.
// Host callback reuses artifact_io; zero callback selects checked kernel IO.
// 64 generation-checked records, 8192 bytes each. No exported FD or raw-pointer cap.
// Record: generation0,state8,parentfd16,dirfd24,writerfd32,parentdev40/ino48,
// dirdev56/ino64,filedev72/ino80,parentlen88,acquisition stage96,name128,parent512.
// States 0=closed/free,1=open,2=sealed,3=failed,4=constructing. Generation never wraps.
// Writable-close uncertainty persists at record104 until accepted disposal.
// Stages 1=parent verified,2=mkdir unverified,3=directory identity,4=dir FD,
// 5=file unverified,6=file identity. Unknown ownership always leaves entries.
// All namespaces/processes must remain cooperative. Checks + unlink are NOT atomic.
.text
.p2align 2
.globl _ultra_temp_artifact_core
.globl _ultra_temp_artifact_core_end
_ultra_temp_artifact_core:
    stp x29, x30, [sp, #-16]!
    // Darwin's frame pointer must address the saved caller FP/LR pair, not args.
    mov x29, sp
    stp x19, x20, [sp, #-16]!
    stp x21, x22, [sp, #-16]!
    stp x23, x24, [sp, #-16]!
    stp x25, x26, [sp, #-16]!
    stp x27, x28, [sp, #-16]!
    sub sp, sp, #1, lsl #12
    sub sp, sp, #704
    stp x0, x1, [sp]
    stp x2, x3, [sp, #16]
    mov x19, x4
    mov x21, x5
    mov x20, #0
    mov x27, #0
    cmp x21, #2
    b.hi L_ta_invalid
    b.eq L_ta_validate_policy
    cbnz x21, L_ta_validate_payload
    // Parse/copy the absolute parent and output capacity before filesystem effects.
    cmp x0, #0
    b.le L_ta_invalid
    cmp x1, #0
    b.le L_ta_invalid
    cmp x1, #4095
    b.hi L_ta_invalid
    cmp x2, #0
    b.le L_ta_invalid
    cmp x3, #4096
    b.hi L_ta_invalid
    adds x9, x0, x1
    b.vs L_ta_invalid
    adds x9, x2, x3
    b.vs L_ta_invalid
    ldrb w9, [x0]
    cmp w9, #47
    b.ne L_ta_invalid
    add x10, sp, #512
    mov x11, #0
L_ta_parent_copy:
    cmp x11, x1
    b.eq L_ta_parent_trim
    ldrb w9, [x0, x11]
    cbz w9, L_ta_invalid
    strb w9, [x10, x11]
    add x11, x11, #1
    b L_ta_parent_copy
L_ta_parent_trim:
    cmp x1, #1
    b.eq L_ta_parent_ready
    sub x11, x1, #1
    ldrb w9, [x10, x11]
    cmp w9, #47
    b.ne L_ta_parent_ready
    sub x1, x1, #1
    b L_ta_parent_trim
L_ta_parent_ready:
    strb wzr, [x10, x1]
    str x1, [sp, #40]
    add x9, x1, #48
    cmp x1, #1
    sub x10, x9, #1
    csel x9, x10, x9, eq
    cmp x9, #4096
    b.hi L_ta_invalid
    cmp x3, x9
    b.lo L_ta_invalid
    b L_ta_process
L_ta_validate_policy:
    cmp x1, #1
    b.hi L_ta_invalid
    b L_ta_process
L_ta_validate_payload:
    cmp x1, #0
    b.lt L_ta_invalid
    cmp x2, #0
    b.lt L_ta_invalid
    cbz x2, L_ta_process
    cbz x1, L_ta_invalid
    adds x9, x1, x2
    b.vs L_ta_invalid
L_ta_process:
    mov x16, #20
    svc #0x80
    mov x25, x0
    add x10, x19, #16
L_ta_claim_process:
    ldaxr x9, [x10]
    cbnz x9, L_ta_check_process
    cbnz x21, L_ta_clear_invalid
    stlxr w11, x25, [x10]
    cbnz w11, L_ta_claim_process
    b L_ta_lock
L_ta_check_process:
    clrex
    cmp x9, x25
    b.ne L_ta_invalid
L_ta_lock:
    ldaxr x9, [x19]
    cbnz x9, L_ta_lock_busy
    mov x9, #1
    stlxr w10, x9, [x19]
    cbnz w10, L_ta_lock
    mov x27, #1
    ldr x23, [x19, #8]
    cbnz x23, L_ta_have_arena
    cbnz x21, L_ta_invalid
    mov x0, #0
    mov x1, #0x80000
    mov x2, #3
    mov x3, #0x1002
    mov x4, #-1
    mov x5, #0
    mov x16, #197
    svc #0x80
    b.cs L_ta_invalid
    mov x23, x0
    str x23, [x19, #8]
L_ta_have_arena:
    cbz x21, L_ta_new
    // Token = 0x5441000000000000 | generation32<<8 | (slot+1).
    ldr x9, [sp]
    and x24, x9, #255
    sub x24, x24, #1
    cmp x24, #64
    b.hs L_ta_invalid
    add x20, x23, x24, lsl #13
    ubfx x10, x9, #8, #32
    cbz x10, L_ta_invalid
    ldr x11, [x20]
    cmp x10, x11
    b.ne L_ta_invalid
    movz x11, #0x5441, lsl #48
    orr x11, x11, x10, lsl #8
    add x12, x24, #1
    orr x11, x11, x12
    cmp x11, x9
    b.ne L_ta_invalid
    ldr x9, [x20, #8]
    cmp x9, #1
    b.lo L_ta_invalid
    cmp x9, #3
    b.hi L_ta_invalid
    cmp x21, #2
    b.eq L_ta_dispose
    cmp x9, #1
    b.ne L_ta_invalid
    b L_ta_seal
L_ta_lock_busy:
    clrex
    yield
    b L_ta_lock
L_ta_clear_invalid:
    clrex
    b L_ta_invalid

// New: reserve one retired-on-wrap generation slot; construct privately under lock.
L_ta_new:
    mov x24, #0
L_ta_find_slot:
    cmp x24, #64
    b.eq L_ta_invalid
    add x20, x23, x24, lsl #13
    ldr x9, [x20, #8]
    cbnz x9, L_ta_next_slot
    ldr x9, [x20]
    mov w10, #-1
    cmp x9, x10
    b.eq L_ta_next_slot
    add x9, x9, #1
    str x9, [x20]
    mov x9, #4
    str x9, [x20, #8]
    mov x9, #-1
    str x9, [x20, #16]
    str x9, [x20, #24]
    str x9, [x20, #32]
    str xzr, [x20, #96]
    str xzr, [x20, #104]
    ldr x9, [sp, #40]
    str x9, [x20, #88]
    add x10, sp, #512
    add x11, x20, #512
    mov x12, #0
L_ta_save_parent:
    ldrb w13, [x10, x12]
    strb w13, [x11, x12]
    add x12, x12, #1
    cbnz w13, L_ta_save_parent
    // Final-component NOFOLLOW; earlier components must be trusted and stable.
    mov x0, x11
    mov x1, #0x0100
    movk x1, #0x0110, lsl #16
    mov x2, #0
    mov x16, #5
    svc #0x80
    b.cs L_ta_new_fail
    str x0, [x20, #16]
    add x1, sp, #128
    mov x16, #339
    svc #0x80
    b.cs L_ta_new_fail
    ldr w9, [sp, #128]
    ldr x10, [sp, #136]
    str x9, [x20, #40]
    str x10, [x20, #48]
    mov x9, #1
    str x9, [x20, #96]
    mov x26, #32
L_ta_new_name:
    add x0, sp, #288
    mov x1, #16
    mov x16, #500
    svc #0x80
    b.cs L_ta_new_fail
    add x10, x20, #128
    adr x11, L_ta_prefix
    mov x12, #0
L_ta_prefix_copy:
    ldrb w9, [x11, x12]
    strb w9, [x10, x12]
    add x12, x12, #1
    cmp x12, #6
    b.ne L_ta_prefix_copy
    add x10, x10, #6
    add x11, sp, #288
    mov x12, #0
    adr x13, L_ta_hex
L_ta_hex_copy:
    ldrb w9, [x11, x12]
    lsr x14, x9, #4
    ldrb w14, [x13, x14]
    strb w14, [x10], #1
    and x9, x9, #15
    ldrb w14, [x13, x9]
    strb w14, [x10], #1
    add x12, x12, #1
    cmp x12, #16
    b.ne L_ta_hex_copy
    strb wzr, [x10]
    ldr x0, [x20, #16]
    add x1, x20, #128
    mov x2, #448
    mov x16, #475
    svc #0x80
    b.cc L_ta_directory_created
    cmp x0, #17
    b.ne L_ta_mkdir_failed
    sub x26, x26, #1
    cbnz x26, L_ta_new_name
    mov x22, #-2
    b L_ta_rollback
L_ta_mkdir_failed:
    // A failed mutation may have uncertain namespace effects (including EINTR).
    // Never infer absence or unlink a guessed name after an unverified mkdir.
    mov x9, #2
    str x9, [x20, #96]
    b L_ta_new_fail
L_ta_directory_created:
    mov x9, #2
    str x9, [x20, #96]
    ldr x0, [x20, #16]
    add x1, x20, #128
    add x2, sp, #128
    mov x3, #32
    mov x16, #470
    svc #0x80
    b.cs L_ta_new_fail
    ldrh w9, [sp, #132]
    and x9, x9, #0xf000
    cmp x9, #0x4000
    b.ne L_ta_new_fail
    ldr w9, [sp, #128]
    ldr x10, [sp, #136]
    str x9, [x20, #56]
    str x10, [x20, #64]
    mov x9, #3
    str x9, [x20, #96]
    ldr x0, [x20, #16]
    add x1, x20, #128
    mov x2, #0x0100
    movk x2, #0x0110, lsl #16
    mov x3, #0
    mov x16, #463
    svc #0x80
    b.cs L_ta_new_fail
    str x0, [x20, #24]
    add x1, sp, #128
    mov x16, #339
    svc #0x80
    b.cs L_ta_new_fail
    ldr w9, [sp, #128]
    ldr x10, [sp, #136]
    ldr x11, [x20, #56]
    ldr x12, [x20, #64]
    cmp x9, x11
    b.ne L_ta_new_fail
    cmp x10, x12
    b.ne L_ta_new_fail
    mov x9, #4
    str x9, [x20, #96]
    ldr x0, [x20, #24]
    mov x1, #448
    mov x16, #124
    svc #0x80
    b.cs L_ta_new_fail
    ldr x0, [x20, #24]
    adr x1, L_ta_program
    mov x2, #0x0b01
    movk x2, #0x0100, lsl #16
    mov x3, #384
    mov x16, #463
    svc #0x80
    b.cs L_ta_new_fail
    str x0, [x20, #32]
    mov x9, #5
    str x9, [x20, #96]
    ldr x0, [x20, #32]
    add x1, sp, #128
    mov x16, #339
    svc #0x80
    b.cs L_ta_new_fail
    ldr w9, [sp, #128]
    ldr x10, [sp, #136]
    str x9, [x20, #72]
    str x10, [x20, #80]
    mov x9, #6
    str x9, [x20, #96]
    // Publish the bounded path only after every resource has been acquired.
    ldr x10, [sp, #16]
    add x11, x20, #512
    ldr x12, [x20, #88]
    mov x13, #0
L_ta_output_parent:
    cmp x13, x12
    b.eq L_ta_output_separator
    ldrb w9, [x11, x13]
    strb w9, [x10, x13]
    add x13, x13, #1
    b L_ta_output_parent
L_ta_output_separator:
    cmp x12, #1
    b.eq L_ta_output_name
    mov w9, #47
    strb w9, [x10, x13]
    add x13, x13, #1
L_ta_output_name:
    add x11, x20, #128
    mov x12, #0
L_ta_output_name_loop:
    ldrb w9, [x11, x12]
    cbz w9, L_ta_output_program
    strb w9, [x10, x13]
    add x12, x12, #1
    add x13, x13, #1
    b L_ta_output_name_loop
L_ta_output_program:
    mov w9, #47
    strb w9, [x10, x13]
    add x13, x13, #1
    adr x11, L_ta_program
    mov x12, #0
L_ta_output_program_loop:
    ldrb w9, [x11, x12]
    strb w9, [x10, x13]
    add x12, x12, #1
    add x13, x13, #1
    cbnz w9, L_ta_output_program_loop
    mov x9, #1
    str x9, [x20, #8]
    ldr x9, [x20]
    movz x0, #0x5441, lsl #48
    orr x0, x0, x9, lsl #8
    add x9, x24, #1
    orr x0, x0, x9
    b L_ta_return
L_ta_next_slot:
    add x24, x24, #1
    b L_ta_find_slot
L_ta_new_fail:
    mov x22, #-1
L_ta_rollback:
    // Attempt bounded cleanup of verified owned objects only; always close once.
    bl L_ta_remove_owned
    cbnz x0, L_ta_rollback_uncertain
    bl L_ta_close_all
    cbnz x0, L_ta_rollback_uncertain_done
    str xzr, [x20, #8]
    mov x0, x22
    b L_ta_return
L_ta_rollback_uncertain:
    bl L_ta_close_all
L_ta_rollback_uncertain_done:
    str xzr, [x20, #8]
    mov x0, #-3
    b L_ta_return

// Seal: validate anchored identities, complete writes, chmod, fstat, CLOSE writer.
L_ta_seal:
    bl L_ta_verify_namespace
    cbnz x0, L_ta_failed
    ldr x25, [x20, #32]
    tbnz x25, #63, L_ta_failed
    ldr x9, [x19, #24]
    cbz x9, L_ta_seal_kernel
    mov x0, x25
    ldp x1, x2, [sp, #8]
    mov x3, #448
    blr x9
    cbnz x0, L_ta_failed
    b L_ta_seal_capture
L_ta_seal_kernel:
    ldr x22, [sp, #8]
    ldr x26, [sp, #16]
L_ta_write_loop:
    cbz x26, L_ta_chmod
    mov x0, x25
    mov x1, x22
    mov x2, #0x100000
    cmp x26, x2
    csel x2, x26, x2, lo
    str x2, [sp, #48]
    mov x16, #4
    svc #0x80
    b.cc L_ta_write_progress
    cmp x0, #4
    b.eq L_ta_write_loop
    b L_ta_failed
L_ta_write_progress:
    cbz x0, L_ta_failed
    ldr x9, [sp, #48]
    cmp x0, x9
    b.hi L_ta_failed
    add x22, x22, x0
    sub x26, x26, x0
    b L_ta_write_loop
L_ta_chmod:
    mov x0, x25
    mov x1, #448
    mov x16, #124
    svc #0x80
    b.cs L_ta_failed
L_ta_seal_capture:
    // Mandatory post-fchmod fstat capture; writer stays acquired until this point.
    mov x0, x25
    add x1, sp, #128
    mov x16, #339
    svc #0x80
    b.cs L_ta_failed
    ldr w9, [sp, #128]
    ldr x10, [sp, #136]
    ldr x11, [x20, #72]
    ldr x12, [x20, #80]
    cmp x9, x11
    b.ne L_ta_failed
    cmp x10, x12
    b.ne L_ta_failed
    str x9, [x20, #72]
    str x10, [x20, #80]
    bl L_ta_verify_namespace
    cbnz x0, L_ta_failed
    // Remove close authority BEFORE close: EINTR must never cause a second close.
    mov x9, #-1
    str x9, [x20, #32]
    mov x0, x25
    mov x16, #6
    svc #0x80
    b.cs L_ta_seal_close_uncertain
    mov x9, #2
    str x9, [x20, #8]
    mov x0, #0
    b L_ta_return
L_ta_seal_close_uncertain:
    mov x9, #1
    str x9, [x20, #104]
L_ta_failed:
    mov x9, #3
    str x9, [x20, #8]
    mov x0, #-3
    b L_ta_return

L_ta_dispose:
    str xzr, [x20, #8]
    ldr x9, [sp, #8]
    mov x22, x9
    ldr x10, [x20, #104]
    cbz x10, L_ta_dispose_policy
    mov x22, #-3
L_ta_dispose_policy:
    cbnz x9, L_ta_dispose_close
    bl L_ta_remove_owned
    cbz x0, L_ta_dispose_close
    mov x22, #-3
L_ta_dispose_close:
    bl L_ta_close_all
    cbz x0, L_ta_dispose_result
    mov x22, #-3
L_ta_dispose_result:
    mov x0, x22
    b L_ta_return

// Namespace verification never follows links; it is NOT conditional atomic unlink.
// x20 record and SP scratch belong to main frame; internal helpers save LR only.
L_ta_verify_namespace:
    str x30, [sp, #352]
    mov x0, #-2
    add x1, x20, #512
    add x2, sp, #128
    mov x3, #32
    mov x16, #470
    svc #0x80
    b.cs L_ta_verify_bad
    ldrh w9, [sp, #132]
    and x9, x9, #0xf000
    cmp x9, #0x4000
    b.ne L_ta_verify_bad
    ldr w9, [sp, #128]
    ldr x10, [sp, #136]
    ldr x11, [x20, #40]
    ldr x12, [x20, #48]
    cmp x9, x11
    b.ne L_ta_verify_bad
    cmp x10, x12
    b.ne L_ta_verify_bad
    ldr x0, [x20, #16]
    add x1, x20, #128
    add x2, sp, #128
    mov x3, #32
    mov x16, #470
    svc #0x80
    b.cs L_ta_verify_bad
    ldrh w9, [sp, #132]
    and x9, x9, #0xf000
    cmp x9, #0x4000
    b.ne L_ta_verify_bad
    ldr w9, [sp, #128]
    ldr x10, [sp, #136]
    ldr x11, [x20, #56]
    ldr x12, [x20, #64]
    cmp x9, x11
    b.ne L_ta_verify_bad
    cmp x10, x12
    b.ne L_ta_verify_bad
    ldr x9, [x20, #96]
    cmp x9, #6
    b.ne L_ta_verify_good
    ldr x0, [x20, #24]
    adr x1, L_ta_program
    add x2, sp, #128
    mov x3, #32
    mov x16, #470
    svc #0x80
    b.cs L_ta_verify_bad
    ldrh w9, [sp, #132]
    and x9, x9, #0xf000
    cmp x9, #0x8000
    b.ne L_ta_verify_bad
    ldr w9, [sp, #128]
    ldr x10, [sp, #136]
    ldr x11, [x20, #72]
    ldr x12, [x20, #80]
    cmp x9, x11
    b.ne L_ta_verify_bad
    cmp x10, x12
    b.ne L_ta_verify_bad
L_ta_verify_good:
    mov x0, #0
    ldr x30, [sp, #352]
    ret
L_ta_verify_bad:
    mov x0, #-3
    ldr x30, [sp, #352]
    ret

L_ta_remove_owned:
    str x30, [sp, #360]
    ldr x9, [x20, #96]
    cmp x9, #1
    b.ls L_ta_remove_good
    cmp x9, #2
    b.eq L_ta_remove_bad
    cmp x9, #5
    b.eq L_ta_remove_bad
    bl L_ta_verify_namespace
    cbnz x0, L_ta_remove_bad
    ldr x9, [x20, #96]
    cmp x9, #6
    b.ne L_ta_remove_directory
    ldr x0, [x20, #24]
    adr x1, L_ta_program
    mov x2, #0
    mov x16, #472
    svc #0x80
    b.cs L_ta_remove_bad
    mov x9, #4
    str x9, [x20, #96]
L_ta_remove_directory:
    ldr x0, [x20, #16]
    add x1, x20, #128
    mov x2, #128
    mov x16, #472
    svc #0x80
    b.cs L_ta_remove_bad
L_ta_remove_good:
    mov x0, #0
    ldr x30, [sp, #360]
    ret
L_ta_remove_bad:
    mov x0, #-3
    ldr x30, [sp, #360]
    ret

L_ta_close_all:
    str x30, [sp, #368]
    str xzr, [sp, #376]
    mov x9, #32
    str x9, [sp, #384]
L_ta_close_loop:
    ldr x9, [sp, #384]
    ldr x0, [x20, x9]
    mov x10, #-1
    str x10, [x20, x9]
    tbnz x0, #63, L_ta_close_next
    mov x16, #6
    svc #0x80
    b.cc L_ta_close_next
    mov x9, #-3
    str x9, [sp, #376]
L_ta_close_next:
    ldr x9, [sp, #384]
    sub x9, x9, #8
    str x9, [sp, #384]
    cmp x9, #16
    b.ge L_ta_close_loop
    ldr x0, [sp, #376]
    ldr x30, [sp, #368]
    ret

L_ta_invalid:
    mov x0, #-1
L_ta_return:
    cbz x27, L_ta_restore
    stlr xzr, [x19]
L_ta_restore:
    add sp, sp, #1, lsl #12
    add sp, sp, #704
    ldp x27, x28, [sp], #16
    ldp x25, x26, [sp], #16
    ldp x23, x24, [sp], #16
    ldp x21, x22, [sp], #16
    ldp x19, x20, [sp], #16
    ldp x29, x30, [sp], #16
    ret
L_ta_program:
    .asciz "program"
L_ta_prefix:
    .ascii "ultra-"
L_ta_hex:
    .ascii "0123456789abcdef"
.p2align 2
_ultra_temp_artifact_core_end:
