fn alias(x as y) -> Int = x + y
fn either(a | a) -> Int = a
fn grouped((x as y)) -> Int = x + y

fn choose(0) -> Int = 100
fn choose(x as y) = x + y

fn plain(x :: Int) -> Int = x + 1

fn count([]) -> Int = 0
fn count(h :: t) = 1 + count(t)

fn main() do
  let bare_alias = fn x as y -> x + y end
  let paren_alias = fn (x as y) -> x + y end
  let bare_or = fn a | a -> a end
  let paren_or = fn (a | a) -> a end
  let clauses = fn 0 -> 0 | a | a when a > 0 -> a |> alias() | x as y -> x + y end
  println("#{alias(3)} #{either(5)} #{grouped(3)} #{choose(0)} #{choose(4)}")
  println("#{bare_alias(3)} #{paren_alias(4)} #{bare_or(5)} #{paren_or(7)}")
  println("#{clauses(0)} #{clauses(4)} #{clauses(-4)} #{count([1, 2, 3])} #{4 |> plain()}")
end
