"""Start stereo odometry for isolated replay, with no flight controller binding."""

from pathlib import Path

from ament_index_python.packages import get_package_share_directory
from launch import LaunchDescription
from launch_ros.actions import ComposableNodeContainer
from launch_ros.descriptions import ComposableNode


def generate_launch_description():
    root = Path(get_package_share_directory("ringil_bringup"))
    slam = ComposableNode(
        package="isaac_ros_cuvslam",
        plugin="nvidia::isaac_ros::visual_slam::VisualSlamNode",
        name="visual_slam_node",
        parameters=[str(root / "config" / "isaac_ros_vslam.yaml")],
        remappings=[
            ("/visual_slam/image_0", "/left/image_rect_mono"),
            ("/visual_slam/camera_info_0", "/left/camera_info_rect"),
            ("/visual_slam/image_1", "/right/image_rect_mono"),
            ("/visual_slam/camera_info_1", "/right/camera_info_rect"),
            ("/visual_slam/tracking/odometry", "/ringil/visual_odom"),
        ],
    )
    container = ComposableNodeContainer(
        name="ringil_stereo",
        namespace="",
        package="rclcpp_components",
        executable="component_container",
        composable_node_descriptions=[slam],
        output="screen",
    )
    return LaunchDescription([container])
