use std/property

enum Ascending { Rule }
fn Ascending.holds (x, y) -> bool effects(pure)
  x < y
end

fn main () effects(io)
  for hi in -3..4
    for budget in -1..32
      match check_pairs<Ascending> (finite (-2) hi) (finite 0 4) budget
        Verified(n) => println "pass {n}"
        Incomplete(n) => println "short {n}"
        Invalid(_) => println "invalid"
        Counterexample(n, point) => println "fail {n} {point.first} {point.second}"
      end
    end
  end
end
