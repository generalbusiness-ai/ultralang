enum Choice<T>
  Low(T)
  High(T)
end

fn choose (x) -> Choice<i64> effects(alloc)
  if x < 0; return Choice.Low(x); end
  Choice.High(x)

fn observe (x) effects(alloc)
  match choose x
    Low(v) => v + 1
    High(v) => v + v
  end
end

fn main () effects(io)
  for i in 0..513
    x = i - 256
    println (observe x)
  end
  println (observe (-9223372036854775807 - 1))
  println (observe 9223372036854775807)
end
