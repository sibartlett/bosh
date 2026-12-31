import { attach, interrupt, release } from "../player/attachment";
import { Receiver, type Instruction } from "../player/synchronized";
import { openLive, discardReceiver, playTogether, takeOver, watchingHere } from "../player/store";
import type { components } from "../schema";

type Plan = components["schemas"]["SyncPlan"];
type Reading = components["schemas"]["SyncReading"];

/** Plans are private to one announced tab and profile. During a handoff
 * the server may send the previous ticket again, even at the same revision. */
export function connectPlayer(
  device: string,
  send: (reading: Reading) => void,
  show: (work: string, ordinary?: boolean, channel?: boolean) => void,
  decline: (session: string, ticket: string, playback: string) => void,
) {
  let current: Receiver | undefined;
  let pending: Receiver | undefined;
  const remove = (receiver: Receiver, unavailable = false) => {
    discardReceiver(receiver, unavailable);
    if (pending === receiver) pending = undefined;
    if (current === receiver) current = undefined;
  };
  return {
    receive(plan: Plan) {
      const { ticket, session, revision, mode } = plan;
      const work = plan.live?.channel ?? plan.work;
      const previous = [pending, current].find((r) => r?.plan.session === session);
      if (plan.release) {
        release(plan, previous);
        if (previous && !previous.active && previous === current) current = undefined;
        return;
      }
      if (mode === "stop" || mode === "unavailable") {
        if (previous && revision >= previous.plan.revision) remove(previous, mode === "unavailable");
        return;
      }
      if (
        !work ||
        !ticket ||
        (previous && (!plan.live || previous.plan.ticket === ticket) && revision < previous.plan.revision)
      )
        return;
      const instruction: Instruction = { ...plan, work, ticket };
      if (previous && previous.plan.ticket === ticket) {
        if (previous.plan.work !== work) return;
        if (pending && previous === current) remove(pending);
        previous.update(instruction);
        return;
      }
      if (plan.live) {
        const volume = current?.volume;
        if (pending) remove(pending);
        if (current) remove(current);
        current = new Receiver(instruction, device, send, () => {});
        current.volume = volume;
        openLive(work, { name: plan.live.name, number: plan.live.number, synchronized: true }, null, null, current);
        show(work, false, true);
        return;
      }
      if (plan.attached) {
        const receiver = new Receiver(instruction, device, send, () => {});
        if (attach(receiver)) current = receiver;
        else {
          receiver.close();
          decline(session, ticket, plan.attached);
        }
        return;
      }
      const volume = previous?.volume ?? current?.volume;
      if (pending) remove(pending);
      // Next renews the ticket in place. A player explicitly rejoining a
      // session after leaving starts over with a fresh revision sequence.
      if (current && (current.plan.session === session || !current.active)) remove(current);
      const receiver: Receiver = new Receiver(instruction, device, send, () => {
        if (pending !== receiver) return;
        pending = undefined;
        current = receiver;
        takeOver(receiver);
        show(work, receiver.original);
      });
      receiver.original = previous?.original ?? false;
      receiver.volume = volume;
      // Even requesting a movie stream ends the local channel. Refuse
      // a paused join before mounting a player that would request it.
      if (mode === "pause" && watchingHere()) {
        pending = receiver;
        receiver.fail();
      } else if (playTogether(receiver)) pending = receiver;
      else {
        current = receiver;
        show(work, receiver.original);
      }
    },
    close(transportLoss = false) {
      if (pending) remove(pending);
      if (current && !(transportLoss && interrupt(current))) remove(current);
    },
  };
}
