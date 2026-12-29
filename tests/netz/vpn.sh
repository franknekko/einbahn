#!/bin/bash
# vpn.sh an|aus   (N=9 vpn.sh an: anderer Tunnelname und andere Adresse, wie nach einem Neuverbinden)
N=${N:-0}; A=10.2.0.$((N+2))
cd "$(dirname "$0")"
up() { ip netns exec $1 python3 tunnel.py $2 $4 $5 >/dev/null 2>&1 & sleep 0.5; ip -n $1 addr add $3 dev $2; ip -n $1 link set $2 mtu 1400 up; }
if [ "$1" = an ]; then
  ip -n srv link show tun1 >/dev/null 2>&1 || up srv tun1 10.2.0.1/24 10.0.0.1
  up app tun$N $A/24 10.0.0.2 10.0.0.1
  ip -n app route add 0.0.0.0/1 dev tun$N; ip -n app route add 128.0.0.0/1 dev tun$N; ip -n app route replace 10.0.0.1/32 dev a0
else pkill -f "tunnel.py tun[0-9] 10.0.0.2"; fi
