"""Makes check runs wait for each other: they share ports, and parallel runs would distort the numbers."""
import socket, time


def wait_for_turn():
    while True:
        try:
            return socket.create_server(("127.0.0.1", 18599))
        except OSError:
            time.sleep(1)
