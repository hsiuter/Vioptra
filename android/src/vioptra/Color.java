package vioptra;

import android.hardware.camera2.CameraCharacteristics;
import android.hardware.camera2.params.ColorSpaceTransform;
import android.hardware.camera2.params.RggbChannelVector;

/** Turns a colour temperature into channel gains with the sensor's own factory calibration. */
final class Color {
    private Color() {
    }

    /** Null when the lens has no calibration data. */
    static RggbChannelVector gains(CameraCharacteristics c, double kelvin) {
        ColorSpaceTransform t1 = c.get(CameraCharacteristics.SENSOR_COLOR_TRANSFORM1);
        ColorSpaceTransform t2 = c.get(CameraCharacteristics.SENSOR_COLOR_TRANSFORM2);
        Integer i1 = c.get(CameraCharacteristics.SENSOR_REFERENCE_ILLUMINANT1);
        Byte i2 = c.get(CameraCharacteristics.SENSOR_REFERENCE_ILLUMINANT2);
        if (t1 == null || i1 == null) {
            return null;
        }
        double[] n = neutral(t1, c.get(CameraCharacteristics.SENSOR_CALIBRATION_TRANSFORM1), kelvin);
        if (t2 != null && i2 != null && kelvinOf(i1) != kelvinOf(i2)) {
            double[] m = neutral(t2, c.get(CameraCharacteristics.SENSOR_CALIBRATION_TRANSFORM2), kelvin);
            double a = 1 / kelvinOf(i1), b = 1 / kelvinOf(i2);
            double w = Math.max(0, Math.min(1, (1 / kelvin - a) / (b - a)));
            for (int k = 0; k < 3; k++) {
                n[k] = n[k] * (1 - w) + m[k] * w;
            }
        }
        if (n[0] <= 0 || n[1] <= 0 || n[2] <= 0) {
            return null;
        }
        double red = n[1] / n[0], blue = n[1] / n[2], low = Math.min(1, Math.min(red, blue));
        float green = (float) (1 / low);
        return new RggbChannelVector((float) (red / low), green, green, (float) (blue / low));
    }

    /** How the sensor sees a white object under black-body light of this temperature. */
    private static double[] neutral(ColorSpaceTransform t, ColorSpaceTransform calibration, double k) {
        double x, y;
        if (k < 4000) {
            x = -0.2661239e9 / (k * k * k) - 0.2343589e6 / (k * k) + 0.8776956e3 / k + 0.179910;
        } else {
            x = -3.0258469e9 / (k * k * k) + 2.1070379e6 / (k * k) + 0.2226347e3 / k + 0.240390;
        }
        if (k < 2222) {
            y = -1.1063814 * x * x * x - 1.34811020 * x * x + 2.18555832 * x - 0.20219683;
        } else if (k < 4000) {
            y = -0.9549476 * x * x * x - 1.37418593 * x * x + 2.09137015 * x - 0.16748867;
        } else {
            y = 3.0817580 * x * x * x - 5.87338670 * x * x + 3.75112997 * x - 0.37001483;
        }
        double[] v = times(t, new double[]{x / y, 1, (1 - x - y) / y});
        return calibration == null ? v : times(calibration, v);
    }

    private static double[] times(ColorSpaceTransform t, double[] v) {
        double[] r = new double[3];
        for (int row = 0; row < 3; row++) {
            for (int col = 0; col < 3; col++) {
                r[row] += t.getElement(col, row).doubleValue() * v[col];
            }
        }
        return r;
    }

    private static double kelvinOf(int illuminant) {
        switch (illuminant) {
            case CameraCharacteristics.SENSOR_REFERENCE_ILLUMINANT1_STANDARD_A:
            case CameraCharacteristics.SENSOR_REFERENCE_ILLUMINANT1_TUNGSTEN:
                return 2856;
            case CameraCharacteristics.SENSOR_REFERENCE_ILLUMINANT1_D50:
                return 5003;
            case CameraCharacteristics.SENSOR_REFERENCE_ILLUMINANT1_D55:
                return 5503;
            case CameraCharacteristics.SENSOR_REFERENCE_ILLUMINANT1_D75:
                return 7504;
            default:
                return 6504;
        }
    }
}
