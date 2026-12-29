import CoreMIDI
import Foundation

let portName = "KATANA" as CFString
let lifetime = Double(CommandLine.arguments[1])!
var client = MIDIClientRef()
var source = MIDIEndpointRef()
var destination = MIDIEndpointRef()

for status in [
    MIDIClientCreate("virtual-katana" as CFString, nil, nil, &client),
    MIDISourceCreate(client, portName, &source),
    MIDIDestinationCreateWithBlock(client, portName, &destination) { _, _ in },
] where status != noErr {
    fatalError("CoreMIDI refused with \(status)")
}
print("the virtual port is there")
Thread.sleep(forTimeInterval: lifetime)
