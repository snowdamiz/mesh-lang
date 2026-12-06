actor sleeper(done :: Channel<String>) do
  send(self(), 17)
  Timer.send_after(self(), 5, 23)
  let start = Monotonic.now_nanos()
  let result = receive do
    after 30 -> 42
  end
  let elapsed = Monotonic.now_nanos() - start
  let first = receive do n -> n + 0 after 1000 -> -1 end
  let second = receive do n -> n + 0 after 1000 -> -1 end
  let start2 = Monotonic.now_nanos()
  let third = receive do n -> n + 0 after 20 -> 77 end
  let elapsed2 = Monotonic.now_nanos() - start2
  let _ = Channel.try_send(done, "#{result} #{first} #{second} #{elapsed >= 30000000} #{third} #{elapsed2 >= 20000000}")
end

actor reminder(start_ns :: Int, done :: Channel<String>) do
  let msg = receive do
    m -> m
    after 3000 -> "timeout"
  end
  let elapsed = Monotonic.now_nanos() - start_ns
  let _ = Channel.try_send(done, "send_after=#{msg}:#{elapsed >= 35000000}")
end

actor plain_target(done :: Channel<String>) do
  let msg = receive do
    m -> m
    after 3000 -> "timeout"
  end
  let _ = Channel.try_send(done, "plain_fn=#{msg}")
end

fn notify_plain() -> Int do
  send(Process.whereis("ordinary-timer-target"), "from_plain_fn")
end

fn run() -> Int!String do
  let done = Channel.bounded(2, :reject_newest)?
  let start = Monotonic.now_nanos()
  Timer.sleep(30)
  println("sleep_ok=#{Monotonic.now_nanos() - start >= 30000000}")

  let _ = spawn(sleeper, done)
  println(Channel.recv(done, 3_000_000_000)?)

  let t0 = Monotonic.now_nanos()
  let target :: Pid<String> = spawn(reminder, t0, done)
  Timer.send_after(target, 35, "ping-#{1 + 2}")
  println(Channel.recv(done, 3_000_000_000)?)

  let plain :: Pid<String> = spawn(plain_target, done)
  let registered = Process.register("ordinary-timer-target", plain)
  println("registered=#{registered}")
  Timer.apply_after(10, notify_plain)
  println(Channel.recv(done, 3_000_000_000)?)
  Ok(0)
end

fn main() do
  case run() do
    Ok(_) -> println("done")
    Err(e) -> println("err=#{e}")
  end
end
