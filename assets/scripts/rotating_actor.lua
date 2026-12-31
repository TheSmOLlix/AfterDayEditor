-- AfterDay Engine Sample Actor Script (Lua 5.4)
local phase = 0.0

function BeginPlay(self)
    phase = 0.0
    Engine.log("ClearCoatOrb BeginPlay at Y = " .. string.format("%.2f", select(2, self:get_position())))
end

function Tick(self, dt)
    phase = phase + dt
    local x, _, z = self:get_position()
    local hover_y = 1.45 + math.sin(phase * 2.2) * 0.25
    self:set_position(x, hover_y, z)
    self:rotate_euler_deg(0.0, 38.0 * dt, 0.0)

    if Input.is_key_down("R") then
        self:set_material_color(0.95, 0.28, 0.22, 1.0)
    elseif Input.is_key_down("B") then
        self:set_material_color(0.14, 0.45, 0.92, 1.0)
    end
end

function EndPlay(self)
    Engine.log("ClearCoatOrb EndPlay")
end
