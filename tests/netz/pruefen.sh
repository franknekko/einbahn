#!/bin/bash
# Gesamtprüfung (root, Linux): VPN-Abbruch mitten im Download, Magnet nur über DHT, kein Paket am VPN vorbei.
cd "$(dirname "$0")/../.."; W=${1:-/tmp/w}; C=target/release/einbahn-cli; F=0
ok() { if eval "$2"; then echo "OK    $1"; else echo "FEHLER $1"; F=1; fi; }
tests/netz/vpn.sh aus; sleep 0.5; tests/netz/aufbau.sh $W; rm -rf $W/dl* $W/leech $W/*.pcap
ip netns exec inet tc qdisc add dev s1 root tbf rate 80mbit burst 256k latency 50ms
ip netns exec inet python3.12 tests/netz/schwarm.py $W 12000000 >$W/s.log 2>&1 & S=$!
sleep 3
# (ICMP an den VPN-Server ausgenommen: das ist der Kernel, wenn der Test-Tunnel beendet wird)
# Alles, was mit der echten IP beim Schwarm ankäme, und alles, was die App unverschlüsselt über "WLAN" schickt
ip netns exec inet tcpdump -i s1 -w $W/schwarm.pcap -U host 10.0.0.2 2>/dev/null & T1=$!
ip netns exec app tcpdump -i a0 -w $W/wlan.pcap -U 'not arp and not (udp port 51820 and host 10.0.0.1) and not (icmp and host 10.0.0.1)' 2>/dev/null & T2=$!
sleep 0.5; ip netns exec app strace -f -e trace=connect,sendto,sendmsg,setsockopt,bind,listen -o $W/strace.txt $C $W/probe.torrent $W/dl1 > $W/dl1.log & 
sleep 3; ok "ohne VPN: wartet, lädt nichts" "tail -1 $W/dl1.log | grep -q 'WaitingForVpn 0 B'"
tests/netz/vpn.sh an; sleep 5; ok "mit VPN: lädt" "tail -1 $W/dl1.log | grep -q Downloading"; tail -1 $W/dl1.log
tests/netz/vpn.sh aus; sleep 1.5; A=$(tail -1 $W/dl1.log); sleep 4; B=$(tail -1 $W/dl1.log)
ok "VPN weg: angehalten, kein weiteres Byte" "[ '$A' = '$B' ] && echo '$B' | grep -q WaitingForVpn"; echo "$B"
tests/netz/vpn.sh an
for i in $(seq 25); do tail -1 $W/dl1.log | grep -q Done && break; sleep 1; done
ok "VPN zurück: fertig und Dateien identisch" "diff -r $W/seed/Probe $W/dl1/Probe"
H=$(python3.12 -c "import libtorrent as l;print(l.torrent_info('$W/probe.torrent').info_hash())")
timeout 60 ip netns exec app $C "magnet:?xt=urn:btih:$H" $W/dl2 10.9.0.2:7001 > $W/dl2.log
ok "Magnet ohne Tracker (DHT): Dateien identisch" "diff -r $W/seed/Probe $W/dl2/Probe"; tail -1 $W/dl2.log
timeout 30 ip netns exec app $C $W/probe.torrent $W/dl3 nur=1,3 > $W/dl3.log
ok "Auswahl: nur gewählte Dateien, identisch" "[ $(find $W/dl3/Probe -type f | wc -l) = 2 ] && (cd $W/dl3/Probe && find . -type f -exec cmp {} $W/seed/Probe/{} \; -print | wc -l | grep -qx 2)"; (cd $W/dl3/Probe && find . -type f); tail -1 $W/dl3.log
kill $T1 $T2 $S; sleep 0.5; tests/netz/vpn.sh aus
ok "Schwarm sah nie die echte IP" "[ $(tcpdump -r $W/schwarm.pcap 2>/dev/null | wc -l) = 0 ]"
ok "kein Paket am Tunnel vorbei" "[ $(tcpdump -r $W/wlan.pcap 2>/dev/null | wc -l) = 0 ]"
ok "kein offener Port (listen)" "! grep -q 'listen(' $W/strace.txt"
python3 - $W <<'P'
import json,sys; r=json.load(open(sys.argv[1]+"/bericht.json")); us={k:v for k,v in r["peers"].items()}
print(json.dumps(us)); t=[x for x in r["tracker"] if x[1]!="10.9.0.2"]; print("Tracker sah:",{(x[1],"hochgeladen",x[2]) for x in t})
bad=any(v["inhalte_von_uns"] or v["stuecke_angeboten"] for v in us.values()) or not us or any(x[2]!="0" for x in t)
print("FEHLER Upload" if bad else "OK    0 Byte Inhalte gesendet, nichts angeboten"); sys.exit(bad)
P
[ $? = 0 ] && [ $F = 0 ] && echo "ALLES OK"
