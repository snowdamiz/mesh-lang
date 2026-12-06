actor consume(input :: Channel<Int>, output :: Channel<Int>) do
  case Channel.recv(input, 2_000_000_000) do
    Ok(n) -> Channel.try_send(output, n + 1)
    Err(e) -> Err(e)
  end
end
fn round_trip() -> Int!String do
  let input = Channel.bounded(4, :reject_newest)?
  let output = Channel.bounded(4, :reject_newest)?
  spawn(consume, input, output)
  Timer.sleep(40)
  let _ = Channel.try_send(input, 41)?
  Channel.recv(output, 2_000_000_000)
end
fn main() do
  case round_trip() do
    Ok(n) -> println("channel #{n}")
    Err(e) -> println(e)
  end
end
