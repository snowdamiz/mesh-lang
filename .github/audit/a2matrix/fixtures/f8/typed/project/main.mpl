actor echo(r :: Pid<Int>) do
  receive do
    n -> send(r, n + 1)
    after 2000 -> panic("echo timeout")
  end
end
actor coordinator() do
  let a = spawn(echo, self())
  let b = spawn(echo, self())
  println("#{a} #{b} #{a == a} #{a != b}")
  send(a, 41)
  let v = receive do n -> n + 0 after 2000 -> -1 end
  println("first=#{v}")
  send(b, 9)
  let x = receive do n -> n + 0 after 2000 -> -1 end
  println("second=#{x}")
end
fn main() do
  spawn(coordinator)
end
