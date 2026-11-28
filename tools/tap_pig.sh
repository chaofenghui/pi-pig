#!/system/bin/sh
# Tap the pig and screenshot the bubble in one shot (no host round-trip lag).
M=$(dumpsys window windows | grep -A5 'Window #.*com.pipig.app' | grep -oE 'mAttrs=\{\([0-9]+,[0-9]+' | grep -oE '[0-9]+,[0-9]+' | head -1)
X=$(echo $M | cut -d, -f1)
Y=$(echo $M | cut -d, -f2)
input tap $((X+133)) $((Y+350))
sleep 1
screencap -p /data/local/tmp/pigshot.png
echo "window=$X,$Y"