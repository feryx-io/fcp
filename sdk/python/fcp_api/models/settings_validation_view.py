from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from typing import cast

if TYPE_CHECKING:
  from ..models.restart_notice_view import RestartNoticeView





T = TypeVar("T", bound="SettingsValidationView")



@_attrs_define
class SettingsValidationView:
    """ What a change would do.

        Attributes:
            valid (bool):
            problems (list[str]): Why it would be refused.
            confirm_required (list[str]): The admin's own lifelines it touches (§2.8): each needs `confirm`.
            restart (list[RestartNoticeView]):
     """

    valid: bool
    problems: list[str]
    confirm_required: list[str]
    restart: list[RestartNoticeView]
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        from ..models.restart_notice_view import RestartNoticeView # noqa: PLC0415
        valid = self.valid

        problems = self.problems



        confirm_required = self.confirm_required



        restart = []
        for restart_item_data in self.restart:
            restart_item = restart_item_data.to_dict()
            restart.append(restart_item)




        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "valid": valid,
            "problems": problems,
            "confirm_required": confirm_required,
            "restart": restart,
        })

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.restart_notice_view import RestartNoticeView # noqa: PLC0415
        d = dict(src_dict)
        valid = d.pop("valid")

        problems = cast(list[str], d.pop("problems"))


        confirm_required = cast(list[str], d.pop("confirm_required"))


        restart = []
        _restart = d.pop("restart")
        for restart_item_data in (_restart):
            restart_item = RestartNoticeView.from_dict(restart_item_data)



            restart.append(restart_item)


        settings_validation_view = cls(
            valid=valid,
            problems=problems,
            confirm_required=confirm_required,
            restart=restart,
        )


        settings_validation_view.additional_properties = d
        return settings_validation_view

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
