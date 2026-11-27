[bosh]
title="Bosh"
desc="Bosh media server: the web client, the API and Jellyfin's apps"
port_forward="no"
dst.ports="2674/tcp"

[bosh_discovery]
title="Bosh (finding the server)"
desc="Jellyfin's apps looking for servers on the local network"
port_forward="no"
dst.ports="7359/udp"
