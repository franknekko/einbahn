#!/bin/bash
# Full check (root, Linux): VPN drops in the middle of a download, magnet via DHT only, no packet outside the VPN.
cd "$(dirname "$0")/../.."; W=${1:-/tmp/w}; C=target/release/einbahn-cli; F=0
ok() { if eval "$2"; then echo "OK    $1"; else echo "FAIL $1"; F=1; fi; }
tests/net/vpn.sh off; sleep 0.5; tests/net/setup.sh $W; rm -rf $W/dl* $W/leech $W/*.pcap
ip netns exec inet tc qdisc add dev s1 root tbf rate 80mbit burst 256k latency 50ms
ip netns exec inet python3.12 tests/net/swarm.py $W 12000000 >$W/s.log 2>&1 & S=$!
sleep 3
# (Except ICMP to the VPN server: that is the kernel when the test tunnel ends)
# Everything that would reach the swarm with the real IP, and everything the app sends unencrypted over "Wi-Fi"
ip netns exec inet tcpdump -i s1 -w $W/swarm.pcap -U host 10.0.0.2 2>/dev/null & T1=$!
ip netns exec app tcpdump -i a0 -w $W/wifi.pcap -U 'not arp and not (udp port 51820 and host 10.0.0.1) and not (icmp and host 10.0.0.1)' 2>/dev/null & T2=$!
sleep 0.5; ip netns exec app strace -f -e trace=connect,sendto,sendmsg,setsockopt,bind,listen -o $W/strace.txt $C $W/demo.torrent $W/dl1 > $W/dl1.log & 
sleep 3; ok "without VPN: waits, downloads nothing" "tail -1 $W/dl1.log | grep -q 'WaitingForVpn 0 B'"
tests/net/vpn.sh on; sleep 5; ok "with VPN: downloads" "tail -1 $W/dl1.log | grep -q Downloading"; tail -1 $W/dl1.log
tests/net/vpn.sh off; sleep 1.5; A=$(tail -1 $W/dl1.log); sleep 4; B=$(tail -1 $W/dl1.log)
ok "VPN gone: stopped, not one more byte" "[ '$A' = '$B' ] && echo '$B' | grep -q WaitingForVpn"; echo "$B"
tests/net/vpn.sh on
for i in $(seq 25); do tail -1 $W/dl1.log | grep -q Done && break; sleep 1; done
ok "VPN back: finished, files identical" "diff -r $W/seed/Demo $W/dl1/Demo"
H=$(python3.12 -c "import libtorrent as l;print(l.torrent_info('$W/demo.torrent').info_hash())")
timeout 60 ip netns exec app $C "magnet:?xt=urn:btih:$H" $W/dl2 10.9.0.2:7001 > $W/dl2.log
ok "magnet without tracker (DHT): files identical" "diff -r $W/seed/Demo $W/dl2/Demo"; tail -1 $W/dl2.log
timeout 30 ip netns exec app $C $W/demo.torrent $W/dl3 only=1,3 > $W/dl3.log
ok "selection: only the chosen files, identical" "[ $(find $W/dl3/Demo -type f | wc -l) = 2 ] && (cd $W/dl3/Demo && find . -type f -exec cmp {} $W/seed/Demo/{} \; -print | wc -l | grep -qx 2)"; (cd $W/dl3/Demo && find . -type f); tail -1 $W/dl3.log
kill $T1 $T2 $S; sleep 0.5; tests/net/vpn.sh off
ok "swarm never saw the real IP" "[ $(tcpdump -r $W/swarm.pcap 2>/dev/null | wc -l) = 0 ]"
ok "no packet outside the tunnel" "[ $(tcpdump -r $W/wifi.pcap 2>/dev/null | wc -l) = 0 ]"
ok "no open port (listen)" "! grep -q 'listen(' $W/strace.txt"
python3 - $W <<'P'
import json,sys; r=json.load(open(sys.argv[1]+"/report.json")); us={k:v for k,v in r["peers"].items()}
print(json.dumps(us)); t=[x for x in r["tracker"] if x[1]!="10.9.0.2"]; print("tracker saw:",{(x[1],"uploaded",x[2]) for x in t})
bad=any(v["content_from_us"] or v["pieces_offered"] for v in us.values()) or not us or any(x[2]!="0" for x in t)
print("FAIL upload" if bad else "OK    0 bytes of content sent, nothing offered"); sys.exit(bad)
P
[ $? = 0 ] && [ $F = 0 ] && echo "ALL OK"
