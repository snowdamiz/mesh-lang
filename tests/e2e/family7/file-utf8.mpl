import File

fn main() do
  case File.read("utf8.txt") do
    Ok(s) -> println("read_e:ok:#{s}")
    Err(e) -> println("read_e:err:#{e}")
  end

  let _ = File.write("multi.txt", "héllo\n世界\n")
  let sz_m = case File.size("multi.txt") do
    Ok(n) -> n
    Err(_) -> -1
  end
  case File.read("multi.txt") do
    Ok(s) -> println("rw_multi:ok:#{s}|size:#{sz_m}")
    Err(e) -> println("rw_multi:err:#{e}")
  end

  let _ = File.write("empty.txt", "")
  let sz_e = case File.size("empty.txt") do
    Ok(n) -> n
    Err(_) -> -1
  end
  case File.read("empty.txt") do
    Ok(s) -> println("empty:ok:#{s}|size:#{sz_e}")
    Err(e) -> println("empty:err:#{e}")
  end

  let _ = File.append("cycle.txt", "A")
  let _ = File.append("cycle.txt", "B")
  let ex1 = File.exists("cycle.txt")
  let cyc = case File.read("cycle.txt") do
    Ok(s) -> "ok:#{s}"
    Err(e) -> "err:#{e}"
  end
  let _ = File.delete("cycle.txt")
  let ex2 = File.exists("cycle.txt")
  println("append:#{cyc}|exists_before:#{ex1}|exists_after:#{ex2}")

  case File.read("missing.txt") do
    Ok(_) -> println("missing:ok")
    Err(_) -> println("missing:err")
  end

  case File.read("bad_utf8.bin") do
    Ok(_) -> println("invalid_utf8:ok")
    Err(_) -> println("invalid_utf8:err")
  end

  case File.size("subdir") do
    Ok(n) -> println("dir_size:ok:#{n}")
    Err(e) -> println("dir_size:err:#{e}")
  end

  case File.delete("missing.txt") do
    Ok(_) -> println("del_missing:ok")
    Err(_) -> println("del_missing:err")
  end
end
