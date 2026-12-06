fn f(a) = case a do :ready -> 1; _ -> 0 end
fn main() do
  println("#{f(:ready)} #{f(:waiting)} #{f(:readyNow)}")
end
