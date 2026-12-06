actor child(parent :: Pid<Int>) do
  receive do
    n -> send(parent, n + 1)
    after 2000 -> send(parent, -1)
  end
end
actor pair(parent :: Pid<Int>) do
  let peer = spawn grouped(child, self())
  send(peer, 41)
  let n = receive do x -> x + 0 after 2000 -> -2 end
  send(parent, n)
  send(parent, if peer != self() do 1 else 0 end)
end
actor coordinator() do
  let p = spawn grouped(pair, self())
  let v = receive do n -> n + 0 after 2000 -> -3 end
  let x = receive do n -> n + 0 after 2000 -> -4 end
  println("#{v} #{x} #{p != self()}")
end
fn main() do
  spawn(coordinator)
end
