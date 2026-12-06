fn main() do
  let f = fn (:ready) -> 1 | (_) -> 0 end
  println("#{f(:ready)} #{f(:waiting)}")
end
