using Gravity.Game3D.Skills;

static void Require(bool condition, string message)
{
    if (!condition) throw new Exception(message);
}

// Minimal single-inertia fixture; the actual articulated solver is not linked.
static (float position, float velocity) Simulate(bool generated)
{
    const float dt = 1f / (60 * 8);
    float position = 0, velocity = 0;
    for (int frame = 0; frame < 600; frame++)
    {
        float target = frame < 300 ? 0.75f : -0.5f;
        for (int substep = 0; substep < 8; substep++)
        {
            float torque;
            if (generated)
            {
                MotorIntent intent = GravityControllerAdapter.Compute(target, position, velocity, 16, 8, 8);
                Require(intent.Present == (MotorChannelMask.Kp | MotorChannelMask.Kd |
                    MotorChannelMask.FeedforwardTorque | MotorChannelMask.MaxTorque), "channel ownership");
                Require(intent.Kp == 0 && intent.Kd == 0 && intent.MaxTorque == 8, "default gains disabled");
                // Mirrors the explicit feedforward/limit contract of ApplyResolvedMotor.
                torque = Math.Clamp(intent.FeedforwardTorque, -intent.MaxTorque, intent.MaxTorque);
            }
            else
            {
                double desired = 16.0 * ((double)target - position) - 8.0 * velocity;
                torque = (float)Math.Clamp(desired, -8, 8);
            }
            Require(float.IsFinite(torque) && MathF.Abs(torque) <= 8, "torque bounded");
            velocity += torque * dt; // unit inertia
            position += velocity * dt;
        }
    }
    return (position, velocity);
}

var expected = Simulate(false);
_ = Simulate(true);
long before = GC.GetAllocatedBytesForCurrentThread();
var result = Simulate(true);
long allocated = GC.GetAllocatedBytesForCurrentThread() - before;
Require(result == expected, "trajectory mismatch");
Require(MathF.Abs(result.position + 0.5f) < 0.003f && MathF.Abs(result.velocity) < 0.01f, "settling error");
Require(allocated == 0, "substep allocations");
foreach (float invalid in new[] { -1f, float.NaN, float.PositiveInfinity })
{
    try { GravityControllerAdapter.Compute(0, 0, 0, 1, 1, invalid); throw new Exception("accepted invalid limit"); }
    catch (ArgumentOutOfRangeException) { }
}
Console.WriteLine($"Gravity MotorIntent integration fixture passed: frames=600 substeps=4800 final_position={result.position:R} final_velocity={result.velocity:R} allocations={allocated}");
