fn main() do
  case IO.read_line() do
    Ok(s) -> println("Ok(" <> s <> ")")
    Err(e) -> println("Err_nonempty=#{String.length(e) > 0}")
  end
end
