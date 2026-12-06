actor reminder() do
  receive do
    msg -> println("reminder #{msg}")
    after 2000 -> println("no reminder")
  end
end
fn main() do
  let pid = spawn(reminder)
  Timer.send_after(pid, 45, 73)
  Timer.sleep(200)
end
