actor collector(parent :: Pid<Int>, remaining :: Int) do
  receive do
    n ->
      send(parent, n + 0)
      if remaining > 1 do
        collector(parent, remaining - 1)
      end
    after 2000 ->
      send(parent, -1)
      ()
  end
end
actor sender(target :: Pid<Int>, a :: Int, b :: Int) do
  send(target, a)
  send(target, b)
end
actor driver() do
  let p = spawn(collector, self(), 4)
  spawn(sender, p, 1, 2)
  spawn(sender, p, 10, 20)
  let a = receive do n -> n + 0 after 2000 -> -1 end
  let b = receive do n -> n + 0 after 2000 -> -2 end
  let c = receive do n -> n + 0 after 2000 -> -3 end
  let d = receive do n -> n + 0 after 2000 -> -4 end
  println("#{a} #{b} #{c} #{d}")
end
fn main() do
  spawn(driver)
end
