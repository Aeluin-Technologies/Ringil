# ROS 2 boundary

Ringil uses Lyrical. The analytics process reads one Float64 topic on a
loopback Zenoh router. It has no flight controller serial device or command
topic. PX4 runs independently. No flight bridge is started by this package.

## Offline stereo replay

The optional launch targets
[isaac_ros_cuvslam 5.1.0](https://github.com/NVIDIA-ISAAC-ROS/isaac_ros_visual_slam/tree/c7c42a02d4c870e4e0621ea486d4fda564881142/isaac_ros_cuvslam).
Use a separate simulation domain on an isolated GPU test machine with this
package and the NVIDIA runtime installed. From this directory run

```bash
colcon build --packages-select ringil_bringup
source install/setup.bash
export ROS_DOMAIN_ID=73
ros2 launch ringil_bringup perception.launch.py
```

Replay calibrated rectified monochrome stereo images and CameraInfo on
`/{left,right}/image_rect_mono` and `/{left,right}/camera_info_rect`. Provide
the corresponding static transforms from `base_link` to
`left_camera_optical` and `right_camera_optical`. Inspect
`/ringil/visual_odom` against recorded ground truth. The launch leaves TF
ownership to the replay. It has only been checked statically.

## Isolated flight simulation

From the repository root, run `python3 -B tests/sitl.py` with Docker on ARM64.
The pinned PX4 SIH process has no network, mounted host directories or flight
devices. It reads vehicle status and two simulated IMU samples, then shuts down.
It fails on a wrong firmware version, an armed or failsafe status, absent
measurements, stalled timestamps or incomplete shutdown. This exercises the
simulator alone. The packaged firmware lacks the native Zenoh command.

See [qualification](../docs/qualification.md) for the middleware and flight
stack selection, licensing and release gates.
