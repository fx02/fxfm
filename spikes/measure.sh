#!/bin/bash
# measure.sh <label> <binary> [ENV=VAL...]: start-up, idle and scrolling cost of a prototype (macOS).
export LC_ALL=C
label=$1; bin=$2; shift 2
cpu() { ps -o time= -p $1 | awk -F'[:.]' '{print ($1*60+$2)+("0."$3)}'; }
fp() { footprint $1 2>/dev/null | sed -n 2p | sed 's/.*Footprint: //; s/ (.*//'; }
log=$(mktemp)
env "$@" SPIKE_AUTOSCROLL=5 "$bin" 2>$log & pid=$!
sleep 0.8; fp0=$(fp $pid)
c1=$(cpu $pid); sleep 5.2; c2=$(cpu $pid)     # 1 s settle + 5 s autoscroll
fp1=$(fp $pid)
sleep 1; c3=$(cpu $pid); sleep 10; c4=$(cpu $pid)  # 10 s idle
fp2=$(fp $pid)
kill $pid; wait $pid 2>/dev/null
first=$(grep -o "first frame after [0-9]* ms" $log | grep -o "[0-9]* ms")
frames=$(grep -o "[0-9]* frames" $log)
printf "%-22s first frame %-7s | footprint start %-8s after scroll %-8s idle %-8s | CPU scroll %5.0f%%  idle %4.1f%% | %s\n" \
  "$label" "$first" "$fp0" "$fp1" "$fp2" $(echo "($c2-$c1)/5.2*100" | bc -l) $(echo "($c4-$c3)/10*100" | bc -l) "$frames"
rm -f $log
