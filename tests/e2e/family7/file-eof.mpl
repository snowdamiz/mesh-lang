import File

fn show_bytes(label :: String, r :: Result<Bytes, String>) do
  case r do
    Ok(b) -> println("#{label}:ok:#{Bytes.to_hex(b)}:len=#{Bytes.length(b)}")
    Err(e) -> println("#{label}:err:#{e}")
  end
end

fn main() do
  show_bytes("all", File.read_bytes("sample.bin", 0, 3))
  show_bytes("near_eof", File.read_bytes("sample.bin", 2, 2))
  show_bytes("at_eof", File.read_bytes("sample.bin", 3, 2))
  show_bytes("past_eof", File.read_bytes("sample.bin", 10, 2))
  case File.read_bytes("missing.bin", 0, 1) do
    Ok(_) -> println("missing:ok")
    Err(_) -> println("missing:err")
  end
end
