fn f((:ready, n)) -> Int = n
fn f((_, _)) = 0
fn main() do
  println("#{f((:ready, 7))} #{f((:waiting, 7))}")
end
