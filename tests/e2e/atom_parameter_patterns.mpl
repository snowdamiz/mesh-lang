fn f(:other) = 2
fn f(:ready :: Atom) = 1
fn f(_) = 0

fn main() do
  let bare = fn :other -> 2 | :ready :: Atom -> 1 | _ -> 0 end
  let paren = fn (:other) -> 2 | (:ready :: Atom) -> 1 | (_) -> 0 end
  println("#{f(:ready)} #{f(:waiting)} #{f(:other)}")
  println("#{bare(:ready)} #{bare(:waiting)} #{bare(:other)}")
  println("#{paren(:ready)} #{paren(:waiting)} #{paren(:other)}")
end
