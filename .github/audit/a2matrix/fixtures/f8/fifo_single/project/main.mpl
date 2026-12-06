actor collector(parent :: Pid<Int>, acc :: Int, count :: Int) do
  receive do
    n ->
      if count == 3 do
        send(parent, acc * 10 + n)
      else
        collector(parent, acc * 10 + n, count + 1)
      end
    after 2000 -> send(parent, -1)
  end
end
actor driver() do
  let p = spawn(collector, self(), 0, 1)
  let a = send(p, 1)
  let b = p |> send(2)
  let c = 3 |2> send(p)
  let v = receive do n -> n + 0 after 2000 -> -2 end
  println("#{a} #{b} #{c} #{v}")
end
fn main() do
  spawn(driver)
end
