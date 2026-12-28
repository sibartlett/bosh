// Keep credentials off the command line. Only the parent process reads these frames.
import { createInterface } from "node:readline";

const lines = createInterface({ input: process.stdin });
let socket;
for await (const line of lines) {
  if (!socket) {
    const { port, authorization } = JSON.parse(line);
    socket = new WebSocket(`ws://127.0.0.1:${port}/socket`, { headers: { authorization } });
    socket.onmessage = ({ data }) => console.log(JSON.stringify(JSON.parse(data)));
    socket.onclose = ({ code }) => console.log(JSON.stringify({ closed: code }));
  } else {
    socket.send(line);
  }
}
socket?.close();
