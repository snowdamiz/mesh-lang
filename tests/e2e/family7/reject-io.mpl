import File

fn main() do
  let _ = File.read_bytes("x.txt", "0", 1)
  println("unreachable")
end
