import Source

type Issue do
  Failure(Source.ReportError)
end

fn explicit(n :: Int) -> Result<Int, Issue> do
  let mapped = case Source.report(n) do
    Ok(value) -> Ok(value)
    Err(error) -> Err(Failure(error))
  end
  let value = mapped?
  println("explicit reached")
  Ok(value+1)
end

fn combinator(n :: Int) -> Result<Int, Issue> do
  let value = Result.map_err(Source.report(n), fn error -> Failure(error) end)?
  println("combinator reached")
  Ok(value+1)
end

fn show(r :: Result<Int,Issue>) -> String do
  case r do
    Ok(n) -> "ok:#{n}"
    Err(Failure(Source.Unavailable)) -> "unavailable"
    Err(Failure(Source.BadInput)) -> "bad input"
  end
end

fn main() do
  for n in [0,1,2] do
    println(show(explicit(n)))
    println(show(combinator(n)))
  end
end
