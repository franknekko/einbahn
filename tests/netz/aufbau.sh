#!/bin/bash
# Netz: app (10.0.0.2 = "echte IP") -- srv (VPN-Server, leitet auch ohne VPN weiter!) -- inet (Schwarm)
set -e; W=$1; mkdir -p "$W"
for n in app srv inet; do ip netns del $n 2>/dev/null || true; ip netns add $n; ip -n $n link set lo up; done
ip link add a0 netns app type veth peer name a1 netns srv; ip link add s0 netns srv type veth peer name s1 netns inet
ip -n app addr add 10.0.0.2/24 dev a0; ip -n srv addr add 10.0.0.1/24 dev a1; ip -n srv addr add 10.9.0.1/24 dev s0; ip -n inet addr add 10.9.0.2/24 dev s1
ip -n app link set a0 up; ip -n srv link set a1 up; ip -n srv link set s0 up; ip -n inet link set s1 up
ip -n app route add default via 10.0.0.1; ip -n inet route add default via 10.9.0.1; ip netns exec srv sysctl -qw net.ipv4.ip_forward=1
