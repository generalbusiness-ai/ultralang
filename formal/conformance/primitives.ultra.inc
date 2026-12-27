use compiler/ir

fn main () effects(io)
  for i in 0..317
    rule = primitive_contract i
    e = __u_builtin_effects i
    a = memory_builtin i 0
    b = memory_builtin i 1
    c = memory_builtin i 2
    d = memory_builtin i 3
    println "{i} {rule} {e} {a} {b} {c} {d}"
  end
end
