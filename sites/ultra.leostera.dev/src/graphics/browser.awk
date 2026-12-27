# Lower the old SDL examples' surface syntax to the current bare Wasm target.
# Their bounded tables have dense integer keys. One extra field marks presence.
# Native examples use mixed indentation. Keep branches and loop bodies
# readable in the assembled, directly compilable browser source.
function emit(line, op) {
  sub(/^ +/, "", line)
  op = line
  sub(/ .*/, "", op)
  if (line ~ /^(io|fn|tx) [A-Za-z_0-9]+ *\(/) { print "\n" line; depth=1; return }
  if (op ~ /^(state|reg|const)$/) depth=0
  if (op ~ /^(end|else|elif)$/ && depth>1) depth--
  printf "%*s%s\n", 2*depth, "", line
  if (op ~ /^(if|for|while|else|elif)$/ && line !~ /; *end$/) depth++
}
function table(name, cap, cols, args, i, base, stride) {
  size[name]=cap
  stride=cols+1
  width[name]=stride*8
  base="web_" name
  init=init "\n  reg_set " base " (buf_alloc " (cap*width[name]) ")"
  print "reg " base " 0..2147483647 0"
  helpers=helpers "\nfn has_" name " (k) effects(read,state)\n  if k < 0 || k >= " cap "; return 0; end\n  p = ptr_cast(i64, reg_get " base ")\n  return p[k * " stride "]"
  helpers=helpers "\nfn get_" name " (k, col) effects(read,state)\n  if (has_" name " k) == 0; return 0; end\n  p = ptr_cast(i64, reg_get " base ")\n  return p[k * " stride " + col + 1]"
  helpers=helpers "\nfn del_" name " (k) effects(write,state)\n  if k < 0 || k >= " cap "; return 0; end\n  p = ptr_cast(i64, reg_get " base ")\n  p[k * " stride "] = 0\n  return 1"
  helpers=helpers "\nfn count_" name " () effects(read,state)\n  total = 0\n  for k 0 " cap "\n    total += (has_" name " k)\n  end\n  return total"
  args="k"
  for (i=0;i<cols;i++) args=args ", v" i
  helpers=helpers "\nfn put_" name " (" args ") effects(write,state)\n  if k < 0 || k >= " cap "; return 0; end\n  p = ptr_cast(i64, (reg_get " base ") + k * " width[name] ")\n  p[0] = 1"
  for (i=0;i<cols;i++) helpers=helpers "\n  p[" (i+1) "] = v" i
  helpers=helpers "\n  return 1\n"
}
/^tbl / {
  name=$2; cap=$4
  if ($5=="cols") n=$6
  else {
    sub(/.*\(/,""); gsub(/[ )]/,"")
    n=split($0,names,",")
    for (i=1;i<=n;i++) fields[name,names[i]]=i-1
  }
  table(name,cap,n)
  next
}
/^(ext |extern |inv [a-z]| *#| *$)/ { next }
/^(io|fn) main / { skip=1 }
/^(io |fn |tx |state |reg )/ && !/^(io|fn) main / { skip=0 }
/^(io|fn) window_controls / { skip=1 }
# The browser raycaster shares the DDA and map, with its own 3D weapons and HUD.
slug=="doomlike" && /^(io|fn) (draw|draw_column|strip|landscape|weapon_view|hud|pips) / { skip=1 }
/^(io_call|call) window_controls|^ +(io_call|call) window_controls/ { next }
skip { next }
/^ *SDL_(InitSubSystem|PauseAudioDevice) / { next }
/^ *for_tbl / {
  emit("for " $3 " 0 " size[$2])
  emit("if (has_" $2 " " $3 ") == 0; continue; end")
  next
}
/^ *for_range / { sub(/for_range /,"for ") }
/^ *set / { sub(/^ *set /,""); $1=$1 " =" }
/^ *id [^=]/ { sub(/id /,"return ") }
{
  sub(/ +#.*/,"")
  # Normalize SDL's secondary-button mask to 1 before the examples combine
  # it with other booleans using a bitwise AND. Avoid a local shadowing sel.
  sub(/right = and btn 4/, "right = ne (and btn 4) 0")
  sub(/sel = reg_get menu_sel/,"choice = reg_get menu_sel")
  sub(/isnew = eq sel 0/,"isnew = eq choice 0")
  # Ray projections use px and py as local temporaries. Bare assignments
  # to those names otherwise move the player while casting each column.
  if (slug=="doomlike" && FILENAME ~ /\/(ray|render)[.]ultra$/) {
    for (i=1;i<=NF;i++) {
      if (($i=="px" || $i=="py") && (i==1 || $(i-1)!="reg_get")) $i="projected_" $i
    }
  }
  sub(/pcm = buf_alloc (32|40|64)/, "pcm = reg_get web_scratch")
  # Expose the renderer's computed landing row, even at ground contact.
  if (slug=="tetris" && $1=="gshow" && $3=="gt" && $4=="gy") emit("reg_set web_landing_row gy")
  if (slug=="galaga") {
    sub(/step SET_LIVES 3/,"web_player_hit")
    if ($1=="SDL_QueueAudio") sub(/ pcm /," (ptr_cast(u8, pcm)) ")
  }
  if (slug=="life_studio") {
    sub(/(io_call|call) update_life keys mxy/,"web_update_life keys mxy")
    sub(/LIFE_INIT_BUFS ga gb/,"LIFE_INIT_BUFS ptr_to_i64(ga) ptr_to_i64(gb)")
  }
  if (slug=="synth_seq") {
    sub(/SDL_QueueAudio dev wb step_samples/,"web_note dev (ptr_cast(u8, wb)) step_samples")
    if (FILENAME ~ /ui[.]ultra$/) sub(/cur = reg_get cur_step/,"cur = (web_step) - 1")
  }
  if (slug=="asteroids" || slug=="snake") sub(/ = mod /," = web_wrap_index ")
  sub(/ = id /," = ")
  if ($0 ~ /^ *step [A-Z]/) sub(/^ *step /,"")
  if ($0 ~ / = step [A-Z]/) sub(/ = step /," = ")
  gsub(/c_malloc /,"buf_alloc ")
  if ($1=="io") sub(/ -> i64/,"")
  if ($1=="fn") sub(/ -> [0-9]+\.\.[0-9]+/," -> i64")
  if ($1=="fn" && $0 !~ /effects\(pure\)/ && $0 !~ /effects\(trap\)/) sub(/ -> i64/,"")
  if ($0 ~ /tbl_/) {
    for(i=1;i<=NF;i++) if ($i ~ /^tbl_/) {
      name=$(i+1)
      if($i=="tbl_get" && $(i+3) !~ /^[0-9]+$/) {
        if (!((name,$(i+3)) in fields)) {
          print "Unknown table column in " FILENAME ", line " FNR > "/dev/stderr"
          exit 1
        }
        $(i+3)=fields[name,$(i+3)]
      }
      $i=substr($i,5) "_" name
      $(i+1)=""
    }
  }
  emit($0)
}
END {
  print helpers
  print "fn web_tables () effects(alloc,state)" init "\n  return 0"
}
