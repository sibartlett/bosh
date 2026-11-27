[bosh]
title="Bosh"
desc="Bosh media server: the web client, the API and Jellyfin's apps"
port_forward="yes"
dst.ports="2674/tcp,udp"

[bosh_discovery]
title="Bosh (Jellyfin discovery)"
desc="Bosh media server: Jellyfin's apps find it on the local network"
port_forward="no"
dst.ports="7359/udp"

[bosh_mdns]
title="Bosh (mDNS)"
desc="Bosh media server: finding Cast and AirPlay devices on the local network"
port_forward="no"
dst.ports="5353/udp"
