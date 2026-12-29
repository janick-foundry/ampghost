// A MIDI port that answers like a Katana 50 MK II on channel A1 whose sounds
// are all zeros. It lives for as many seconds as the first argument says.
import CoreMIDI
import Foundation

let identityRequest: [UInt8] = [0xF0, 0x7E, 0x7F, 0x06, 0x01, 0xF7]
let identityReply: [UInt8] = [0xF0, 0x7E, 0x00, 0x06, 0x02, 0x41, 0x33, 0x03, 0x00, 0x00, 0x05, 0x00, 0x00, 0x00, 0xF7]
let header: [UInt8] = [0xF0, 0x41, 0x00, 0x00, 0x00, 0x00, 0x33]
let readCommand: UInt8 = 0x11
let dataCommand: UInt8 = 0x12
let longestReply = 241
let packetListSize = 1024

func linear(_ bytes: ArraySlice<UInt8>) -> Int {
    bytes.reduce(0) { $0 * 128 + Int($1) }
}

func sevenBit(_ value: Int) -> [UInt8] {
    [21, 14, 7, 0].map { UInt8(value >> $0 & 0x7F) }
}

var memory: [Int: UInt8] = [linear([0x00, 0x01, 0x00, 0x01]): 1]
for (index, program) in [4, 0, 1, 2, 3, 5, 6, 7, 8].enumerated() {
    memory[linear([0x00, 0x02, 0x00, 0x0C]) + index] = UInt8(program)
}

var client = MIDIClientRef()
var source = MIDIEndpointRef()
var destination = MIDIEndpointRef()
var received: [UInt8] = []

func send(_ message: [UInt8]) {
    let buffer = UnsafeMutableRawPointer.allocate(byteCount: packetListSize, alignment: 8)
    defer { buffer.deallocate() }
    let list = buffer.bindMemory(to: MIDIPacketList.self, capacity: 1)
    let packet = MIDIPacketListInit(list)
    _ = MIDIPacketListAdd(list, packetListSize, packet, 0, message.count, message)
    MIDIReceived(source, list)
}

func answer(_ message: [UInt8]) {
    if message == identityRequest {
        send(identityReply)
        return
    }
    guard message.count >= 14, Array(message[..<7]) == header else { return }
    let start = linear(message[8..<12])
    if message[7] == dataCommand {
        for (index, byte) in message[12..<(message.count - 2)].enumerated() {
            memory[start + index] = byte
        }
    } else if message[7] == readCommand, message.count >= 18 {
        let end = start + linear(message[12..<16])
        for first in stride(from: start, to: end, by: longestReply) {
            let data = (first..<min(first + longestReply, end)).map { memory[$0] ?? 0 }
            let body = sevenBit(first) + data
            let sum = body.reduce(0) { $0 + Int($1) }
            send(header + [dataCommand] + body + [UInt8((128 - sum % 128) % 128), 0xF7])
        }
    }
}

func receive(_ bytes: [UInt8]) {
    for byte in bytes {
        if byte == 0xF0 { received.removeAll() }
        received.append(byte)
        if byte == 0xF7 { answer(received) }
    }
}

for status in [
    MIDIClientCreate("virtual-katana" as CFString, nil, nil, &client),
    MIDISourceCreate(client, "KATANA" as CFString, &source),
    MIDIDestinationCreateWithBlock(client, "KATANA" as CFString, &destination) { list, _ in
        for packet in list.unsafeSequence() { receive(Array(packet.sequence())) }
    },
] where status != noErr {
    fatalError("CoreMIDI refused with \(status)")
}
print("the virtual Katana is on")
Thread.sleep(forTimeInterval: Double(CommandLine.arguments[1])!)
print("the virtual Katana is off")
