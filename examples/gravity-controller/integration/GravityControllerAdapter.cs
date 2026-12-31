using Gravity.Game3D.Skills;

// Optional explicit-PD overlay. Do not mix with Gravity's default implicit Kd.
public static class GravityControllerAdapter
{
    public static MotorIntent Compute(float target, float position, float velocity, float stiffness, float damping, float limit)
    {
        if (!float.IsFinite(target) || !float.IsFinite(position) || !float.IsFinite(velocity)
            || !float.IsFinite(stiffness) || !float.IsFinite(damping) || !float.IsFinite(limit)
            || stiffness < 0 || damping < 0 || limit < 0)
            throw new ArgumentOutOfRangeException(nameof(limit), "Controller inputs must be finite and gains/limit nonnegative.");
        Span<double> input = stackalloc double[] { target, position, velocity, stiffness, damping, limit };
        Span<double> output = stackalloc double[1];
        NitrideNumericPlan.EvaluateDirect(input, output);
        return new MotorIntent
        {
            Present = MotorChannelMask.Kp | MotorChannelMask.Kd |
                MotorChannelMask.FeedforwardTorque | MotorChannelMask.MaxTorque,
            Kp = 0,
            Kd = 0,
            FeedforwardTorque = (float)output[0],
            MaxTorque = limit
        };
    }
}
