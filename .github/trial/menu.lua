-- Changes what the window has to be made anew for, in every frame that somebody sees.
local frames, changes = 0, 0

function Draw(dt)
    frames = frames + 1
    if frames % 2 == 0 then
        Game.set_vsync(not Game.vsync)
        changes = changes + 1
    end
    Screen.rect(Screen.left, Screen.top, Screen.right - Screen.left, Screen.bottom - Screen.top, "#1F6F5C")
    Screen.text("VSync changed " .. changes .. " times, now " .. tostring(Game.vsync), 800, 450, 60, "#FFFFFF", { align = "center" })
end
