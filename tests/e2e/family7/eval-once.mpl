fn noisy(n :: Int) -> Int do
  println("eval #{n}")
  n
end
fn noisy_f(n :: Float) -> Float do
  println("float #{n}")
  n
end
fn main() do
  println("#{Math.max(noisy(1), noisy(2))}")
  println("#{Math.abs(noisy(-3))}")
  println("#{Math.min(noisy_f(1.5),noisy_f(0.5))}")
  println("#{Math.pow(noisy_f(2.0),noisy_f(3.0))}")
end
