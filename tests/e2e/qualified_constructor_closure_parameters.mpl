type Flag do
  A
  B
  C
end

fn twice(n) = n * 2
fn value(Option.Some(n)) = n
fn value(Option.None) = 0

fn main() do
  let f = fn Option.Some(n) -> n | Option.None -> 0 end
  let paren = fn (Option.Some(n)) -> n | (Option.None) -> 0 end
  let unqualified = fn Some(n) -> n | None -> 0 end
  println("#{f(Some(7))} #{f(None)}")
  println("#{paren(Some(7))} #{paren(None)}")
  println("#{unqualified(Some(7))} #{unqualified(None)}")

  let guarded = fn Option.Some(n) when n > 0 -> n |> twice()
    | Option.Some(n) as whole -> value(whole)
    | Option.None -> 0
  end
  let either = fn Flag.A | Flag.B -> 1 | Flag.C -> 0 end
  println("#{guarded(Some(7))} #{guarded(Some(-2))} #{guarded(None)}")
  println("#{either(A)} #{either(B)} #{either(C)}")
end
