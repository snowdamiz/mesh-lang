import File

fn main() do
  let _ = File.write("dest.txt", "old-data")
  let _ = File.write("src.txt", "new-data-é")

  case File.sync("src.txt") do
    Ok(_) -> println("sync_src:ok")
    Err(e) -> println("sync_src:err:#{e}")
  end

  case File.rename("src.txt", "dest.txt") do
    Ok(_) -> println("rename_replace:ok")
    Err(e) -> println("rename_replace:err:#{e}")
  end

  let d_txt = case File.read("dest.txt") do
    Ok(s) -> s
    Err(e) -> "ERR:" <> e
  end
  println("dest:#{d_txt}|src_exists:#{File.exists("src.txt")}")

  let _ = File.write("a.txt", "fresh")
  let rf = case File.rename("a.txt", "b.txt") do
    Ok(_) -> "ok"
    Err(e) -> "err:" <> e
  end
  let b_txt = case File.read("b.txt") do
    Ok(s) -> s
    Err(e) -> "ERR:" <> e
  end
  println("rename_fresh:#{rf}|b:#{b_txt}|a_exists:#{File.exists("a.txt")}")

  let mr = case File.rename("no_such_src.txt", "dest.txt") do
    Ok(_) -> "ok"
    Err(_) -> "err"
  end
  let d_after = case File.read("dest.txt") do
    Ok(s) -> s
    Err(e) -> "ERR:" <> e
  end
  println("missing_rename:#{mr}|dest_preserved:#{d_after}")

  case File.sync("no_such_src.txt") do
    Ok(_) -> println("missing_sync:ok")
    Err(_) -> println("missing_sync:err")
  end
end
