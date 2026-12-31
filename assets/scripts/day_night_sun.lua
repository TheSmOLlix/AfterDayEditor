-- Dynamic Sun & Fog controller in Lua 5.4
local t = 0.0

function BeginPlay(self)
    t = 0.0
    Engine.log("DayNightSunController started")
end

function Tick(self, dt)
    t = t + dt
    local elevation = 14.0 + (math.sin(t * 0.35) * 0.5 + 0.5) * 42.0
    local azimuth = 25.0 + t * 8.0
    World.set_sun_angles(elevation, azimuth)
end

function EndPlay(self)
    Engine.log("DayNightSunController stopped")
end
