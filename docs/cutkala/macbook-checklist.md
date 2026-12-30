# First check on the MacBook

About 45 minutes. Note anything that looks wrong, with the clip you used.

1. **Install.** Follow [Install](../../README.md#install).
2. **Start.** Choose New Reel and drop in one 4K60 vivo clip, one H.265 vivo clip and one Action 6 clip.
3. **Phone clip.** Skin in bright light should look natural, not yellow.
4. **D-Log M clip.** Cutkala should ask for the camera's LUT once, and not for the second clip from the same camera.
5. **Playback.** Add a LUT to each clip and play. Then stack three 4K clips. Watch for stutter, sound gaps and fan noise.
6. **Jumping.** Drag the playhead quickly through the timeline. The picture should follow within about a quarter of a second.
7. **Text.** In the Text Studio, add three styles, change their theme, spacing and movement, and play. Watch for a hitch when a title appears.
8. **360.** Import an `.OSV` file with its `.LRF` file beside it. Drag to look around, set two keyframes, try Horizon level and Follow. Check that the horizon is level, and look closely at the join between the lenses.
9. **Captions.** Make captions of a clip where you speak, in English and in Hindi, and note how long it takes. If they fail or look wrong, start Cutkala from the Terminal with `CUTKALA_SPEECH_DEVICE=cpu` and try again.
10. **Steady and background.** Steady a walking shot. Remove the background behind a person. Play both, export, and compare the file with the monitor.
11. **Beats.** Find the beats of a real song, listen, then select a few clips and choose Cut to the Beat.
12. **Look.** Try dark, light and another accent. Look for cut-off words, uneven edges or movement that feels slow. If the old panels show, choose Reset to Saved Layout in the workspace menu.
13. **Recovery.** Make a change, wait 10 seconds, force quit Cutkala and open it again. Your work should be offered on the start page.
14. **Export.** Export a Reel and a Story. Every check in the list should pass. If one says the video bitrate is too high in the busiest second, write down which clip was on screen: on the Windows laptop a Reel with busy moving water went 5% over the limit. Note how long a 60-second Reel takes. Export one Dolby Vision clip in HDR and look at it in QuickTime and on your phone.
15. **Upload.** Post the 1080 and the Max version of one Reel privately, and compare them on your phone.
