fn f(:ready) -> Int = 1
fn f(_) = 0
fn main() do
  println("#{f(:ready)} #{f(:waiting)}")
end
