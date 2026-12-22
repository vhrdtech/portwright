#import "../lib.typ": *

#show: lab.with(
  title: [Update Portwright itself],
  time: "5 min",
  needs: ([Portwright], [internet for the download]),
  features: ("FW-12", "CLI-10", "CLI-82"),
)

== Goal

Keep Portwright's firmware current, and know how to bring it back if an update goes wrong.

== Steps

#steps(cli: [
  ```sh
  pw fw version                 # the firmware that runs, and the latest release
  pw fw update                  # download, check, flash through the ROM bootloader, reconnect
  pw fw update ./portwright.elf # a local build
  pw fw update --all            # every Portwright on this computer, one after another
  ```
])

== What you should see

The update takes about 45 seconds with a progress bar. Portwright drops off USB, comes back as an STM32 bootloader,
then as Portwright with the new version. The label and settings stay.

#safety[The plug's VBUS turns off during the update and stays off until `pw power on`, unless the setting
  `plug_vbus_at_boot` turns it on.]

#tip[If an update is cut off, Portwright starts the ROM bootloader by itself, and `pw fw first-flash` writes the firmware
  again. If no bootloader shows up, hold the button while you plug Portwright in.]

== What next

- Lab "Add your own method to the firmware": build a firmware of your own and flash it the same way.
