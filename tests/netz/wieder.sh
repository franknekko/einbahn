#!/bin/bash
# Wie lange dauert es nach dem Wiedereinschalten des VPN, bis Daten fließen? Der Tunnel ist schon sichtbar ("grün"),
# leitet aber die ersten Sekunden noch nichts weiter und meldet Ziele als unerreichbar, wie bei echten VPN-Programmen.
# Aufruf: wieder.sh <einbahn-cli> [tote Sekunden] [Tunnelnummer nach dem Neuverbinden]
cd "$(dirname "$0")/../.."; W=/tmp/w; C=${1:-target/release/einbahn-cli}; D=${2:-12}
tests/netz/vpn.sh aus; sleep 0.5; ip netns list | grep -q app || tests/netz/aufbau.sh $W; rm -rf $W/dlw
pkill -f schwarm.py; sleep 0.5
ip netns exec inet tc qdisc replace dev s1 root tbf rate 20mbit burst 256k latency 50ms
ip netns exec inet python3.12 tests/netz/schwarm.py $W 1500000 >$W/s.log 2>&1 & S=$!
sleep 3; tests/netz/vpn.sh an; ip netns exec app $C $W/probe.torrent $W/dlw >$W/dlw.log 2>&1 & 
sleep 9; echo "vorher:  $(tail -1 $W/dlw.log | cut -c1-70)"
tests/netz/vpn.sh aus; sleep 4; echo "aus:     $(tail -1 $W/dlw.log | cut -c1-70)"
ip -n srv route del 10.9.0.0/24; ip -n srv route add unreachable 10.9.0.0/24
N=${3:-0} tests/netz/vpn.sh an; sleep $D; echo "tot:     $(tail -1 $W/dlw.log | cut -c1-70)"; B=$(tail -1 $W/dlw.log | cut -d' ' -f2-3)
ip -n srv route del unreachable 10.9.0.0/24; ip -n srv route add 10.9.0.0/24 dev s0 src 10.9.0.1; N=0
while [ "$(tail -1 $W/dlw.log | cut -d' ' -f2-3)" = "$B" ] && [ $N -lt 45 ]; do sleep 1; N=$((N+1)); done
echo "nachher: $(tail -1 $W/dlw.log | cut -c1-70)"; echo "Tunnel leitet weiter -> Daten nach $N s"
pkill -f "$C $W/probe.torrent $W/dlw"; kill $S; [ $N -lt 20 ]
