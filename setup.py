from setuptools import setup
from setuptools.command.bdist_wheel import bdist_wheel


class StandaloneBinaryWheel(bdist_wheel):
    def get_tag(self):
        # Only compatible target interpreters load the CLI's embedded trace library.
        _, _, platform = super().get_tag()
        return "py3", "none", platform


setup(cmdclass={"bdist_wheel": StandaloneBinaryWheel})
