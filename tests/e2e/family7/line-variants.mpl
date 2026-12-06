fn read_all(idx :: Int) -> Int do
  case IO.read_line() do
    Ok(s) -> do
      println("#{idx}:Ok(#{s})|len=#{String.length(s)}")
      read_all(idx + 1)
    end
    Err(e) -> do
      println("#{idx}:Err(#{e})")
      idx
    end
  end
end

fn main() do
  println("total=#{read_all(0)}")
end
