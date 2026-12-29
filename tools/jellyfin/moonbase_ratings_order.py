"""Paired Moonbase probes. Only the released app gets to drag a row."""

import asyncio

from clients import report
from item_queries import check
from moonbase_ratings_order_web import exercise
from servers import MISSING, Client, restrict

MINE = "/Moonfin/UserRatings/Mine"


def compare(owner, peer, other, origin, collection):
    report("Direct ratings and order")
    a, b = owner.alpha, owner.beta
    order = f"Collections/{collection}/Order"
    path = "/Moonfin/" + order
    missing = f"/Moonfin/Collections/{MISSING}/Order"
    anonymous = Client(owner.port, owner.bosh)

    def read(client):
        return client.setup("GET", path)

    def save(client, ids, status=204, url=path):
        check(client.request("POST", url, ids).status == status, "order save")

    def ratings(client):
        rows = client.setup("GET", MINE)["Items"]
        return [(r["ItemId"], r["Rating"], r["Likes"]) for r in rows]

    for url in (MINE, path):
        check(anonymous.request("GET", url).status == 401, "anonymous read")
    save(anonymous, [], 401)
    check(owner.request("GET", missing).status == (404 if owner.bosh else 200), "missing order")
    save(owner, [a], 404 if owner.bosh else 204, missing)
    save(owner, [b, a])
    for bad, status, normalized in [(["bad"], 400, ["bad"]), ([a, "", a], 400, [a]), ([MISSING], 404, [MISSING])]:
        save(owner, bad, status if owner.bosh else 204)
        check(read(peer) == ([b, a] if owner.bosh else normalized), "invalid or duplicate")
    save(owner, [])
    check(read(peer) == [], "reset")

    restrict(owner, other, [owner.library])
    check(not ratings(other), "unrated")
    for likes, score in [(True, 10), (False, 1)]:
        other.setup("POST", f"/UserItems/{a}/Rating?likes={str(likes).lower()}")
        check(ratings(other) == [(a, score, likes)] and not ratings(owner), "personal rating")
    save(other, [b, a])
    check(read(owner) == [], "separate order")
    edit = f"/Collections/{collection}/Items?ids={b}"
    owner.setup("DELETE", edit)
    check(read(other) == ([a] if owner.bosh else [b, a]), "removed member")
    save(other, [a])
    owner.setup("POST", edit)
    check(read(other) == [a], "client appends new member")
    restrict(owner, other)
    check(not ratings(other), "restricted rating")
    check(other.request("GET", path).status == (404 if owner.bosh else 200), "restricted collection")
    save(other, [b], 404 if owner.bosh else 204)
    restrict(owner, other, [owner.library])
    check(read(other) == ([a] if owner.bosh else [b]), "access restored")
    check(ratings(other) == [(a, 1, False)], "restored rating")
    other.setup("DELETE", f"/UserItems/{a}/Rating")
    check(not ratings(other), "rating cleared")
    save(other, [])

    asyncio.run(exercise(owner, other, origin, order))
    check(read(peer) == [b, a], "second device")
    check(sorted(ratings(peer)) == sorted([(a, 10, True), (b, 1, False)]), "first profile still has its own ratings")
    shared = owner.setup("GET", f"/Items?ParentId={collection}")["Items"]
    check([row["Id"] for row in shared] == [a, b], "shared order")
    save(peer, [])
    check(read(owner) == [], "second device reset")
    restrict(owner, other)
    report("PASS ratings and order")
