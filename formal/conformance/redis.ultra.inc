
// Append to the actual schema so the test executes the original tx bodies.
// Tests may seed registers directly. Reset all five before each attempt.
test redis_formal_edges
  for p in 0..4
    for enabled in 0..2
      for loaded in 0..2
        for clients in 0..257
          for failed in 0..2
            for op in 0..9
              phase = p
              aof_enabled = enabled
              aof_loaded = loaded
              active_conns = clients
              has_error = failed
              status = 0
              match op
                0 => status = BEGIN_LOAD
                1 => status = LOAD_OK
                2 => status = LOAD_ERROR
                3 => status = START_SERVING
                4 => status = INIT_ERROR
                5 => status = CONN_OPEN
                6 => status = CONN_CLOSE
                7 => status = STOP_CLEAN
                _ => status = STOP_ERROR
              end
              println "edge {p} {enabled} {loaded} {clients} {failed} {op} {status} {phase} {aof_enabled} {aof_loaded} {active_conns} {has_error}"
            end
          end
        end
      end
    end
  end
end
