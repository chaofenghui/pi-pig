#!/system/bin/sh
# Tap pig, wait N seconds, screenshot — all on-device to avoid host lag.
N=${1:-4}
M=$(dumpsys window windows | grep -A5 'Window #.*com.pipig.app' | grep -oE 'mAttrs=\{\([0-9]+,[0-9]+' | grep -oE '[0-9]+,[0-9]+' | head -1)
X=$(echo $M | cut -d, -f1)
Y=$(echo $M | cut -d, -f2)
input tap $((X+133)) $((Y+350))
sleep $N
screencap -p /data/local/tmp/pigshot.png
M2=$(dumpsys window windows | grep -A5 'Window #.*com.pipig.app' | grep -oE 'mAttrs=\{\([0-9]+,[0-9]+' | grep -oE '[0-9]+,[0-9]+' | head -1)
echo "tap=$X,$Y now=$M2"