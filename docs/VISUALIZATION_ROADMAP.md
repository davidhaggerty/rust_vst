# Editor previews

The nine editors share mode tabs and an Engaged/Bypassed switch in the same
place, while keeping their own accent colors and scenery. The header preview
shows a setting from the current mode, not a measurement of the audio stream.
It should be useful before pressing play and should not need a repaint timer.

- **Mix:** the configured wet percentage, not the output level. It remains
  visible when the plugin is bypassed so the setting can still be inspected.
- **TimeMachine:** the free time setting, or the selected note in Sync. A
  note value is not converted to milliseconds in the editor without host tempo.
- **GlitchFab Step-Gate:** the programmed gate mask. The highlighted steps are
  the open steps, not a playhead.
- **UtilityStrip:** the Width setting in Doubler, Widen, and M/S; the diagram
  does not measure the signal’s stereo spread.

- **FilterQueen Tilt:** a static frequency-response plot shows the effect of
  Freq and Mix at a 48 kHz reference rate, before Level and the output limiter.
  It is not a spectrum analyzer and does not change when the host sample rate
  changes.

## Where to take it next

Prefer previews that answer a question about the selected effect. An EQ plot
can show which frequencies a band affects; a stereo diagram can show what a
width control changes; a drive plot can explain the shaper where its transfer
function is known. Reuse the DSP’s conversions where possible and label any
approximation. Avoid a moving scope that only makes the panel look busy.

A signal-driven display is worth considering when it reveals something a
host’s output meter cannot, such as gain reduction. Keep any data collection
bounded and allocation-free on the audio thread. Test updates in an actual
host with the pointer still, then close and reopen the editor. Offscreen
screenshots verify layout, not live host repaint behavior.
