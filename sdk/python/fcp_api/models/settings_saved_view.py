from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from typing import cast

if TYPE_CHECKING:
  from ..models.restart_notice_view import RestartNoticeView
  from ..models.settings_change_view import SettingsChangeView





T = TypeVar("T", bound="SettingsSavedView")



@_attrs_define
class SettingsSavedView:
    """ A saved change, and the known nodes that need a restart to take it.

        Attributes:
            change (SettingsChangeView): A change: keys saved together.
            restart (list[RestartNoticeView]):
     """

    change: SettingsChangeView
    restart: list[RestartNoticeView]
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        from ..models.restart_notice_view import RestartNoticeView # noqa: PLC0415
        from ..models.settings_change_view import SettingsChangeView # noqa: PLC0415
        change = self.change.to_dict()

        restart = []
        for restart_item_data in self.restart:
            restart_item = restart_item_data.to_dict()
            restart.append(restart_item)




        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "change": change,
            "restart": restart,
        })

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.restart_notice_view import RestartNoticeView # noqa: PLC0415
        from ..models.settings_change_view import SettingsChangeView # noqa: PLC0415
        d = dict(src_dict)
        change = SettingsChangeView.from_dict(d.pop("change"))




        restart = []
        _restart = d.pop("restart")
        for restart_item_data in (_restart):
            restart_item = RestartNoticeView.from_dict(restart_item_data)



            restart.append(restart_item)


        settings_saved_view = cls(
            change=change,
            restart=restart,
        )


        settings_saved_view.additional_properties = d
        return settings_saved_view

    @property
    def additional_keys(self) -> list[str]:
        return list(self.additional_properties.keys())

    def __getitem__(self, key: str) -> Any:
        return self.additional_properties[key]

    def __setitem__(self, key: str, value: Any) -> None:
        self.additional_properties[key] = value

    def __delitem__(self, key: str) -> None:
        del self.additional_properties[key]

    def __contains__(self, key: str) -> bool:
        return key in self.additional_properties
