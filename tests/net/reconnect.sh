#!/bin/bash
# How long after switching the VPN back on does data flow? The tunnel is already visible ("green"),
# but forwards nothing for the first seconds and reports targets as unreachable, like real VPN apps do.
# Usage: reconnect.sh <einbahn-cli> [dead seconds] [tunnel number after reconnecting]
cd "$(dirname "$0")/../.."; W=/tmp/w; C=${1:-target/release/einbahn-cli}; D=${2:-12}
tests/net/vpn.sh off; sleep 0.5; ip netns list | grep -q app || tests/net/setup.sh $W; rm -rf $W/dlw
pkill -f swarm.py; sleep 0.5
ip netns exec inet tc qdisc replace dev s1 root tbf rate 20mbit burst 256k latency 50ms
ip netns exec inet python3.12 tests/net/swarm.py $W 1500000 >$W/s.log 2>&1 & S=$!
sleep 3; tests/net/vpn.sh on; ip netns exec app $C $W/demo.torrent $W/dlw >$W/dlw.log 2>&1 & 
sleep 9; echo "before:  $(tail -1 $W/dlw.log | cut -c1-70)"
tests/net/vpn.sh off; sleep 4; echo "off:     $(tail -1 $W/dlw.log | cut -c1-70)"
ip -n srv route del 10.9.0.0/24; ip -n srv route add unreachable 10.9.0.0/24
N=${3:-0} tests/net/vpn.sh on; sleep $D; echo "dead:    $(tail -1 $W/dlw.log | cut -c1-70)"; B=$(tail -1 $W/dlw.log | cut -d' ' -f2-3)
ip -n srv route del unreachable 10.9.0.0/24; ip -n srv route add 10.9.0.0/24 dev s0 src 10.9.0.1; N=0
while [ "$(tail -1 $W/dlw.log | cut -d' ' -f2-3)" = "$B" ] && [ $N -lt 45 ]; do sleep 1; N=$((N+1)); done
echo "after:   $(tail -1 $W/dlw.log | cut -c1-70)"; echo "tunnel forwards -> data after $N s"
pkill -f "$C $W/demo.torrent $W/dlw"; kill $S; [ $N -lt 20 ]
