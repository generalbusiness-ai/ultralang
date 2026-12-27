
// Replay every certified state with FILL -1 through 4 followed by SELL.
// Each attempt starts from the original pair, including calls that reject.
test stock_formal_edges
  for y in 0..6
    for x in 0..(6-y)
      for op in 0..7
        stock = x
        sold = y
        status = if op == 6 then SELL else FILL (op-1) end
        println "stock {x} {y} {op} {status} {stock} {sold}"
      end
    end
  end
end
