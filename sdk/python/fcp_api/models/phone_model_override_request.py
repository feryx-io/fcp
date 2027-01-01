from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="PhoneModelOverrideRequest")



@_attrs_define
class PhoneModelOverrideRequest:
    """ A tenant's override of a platform model.

        Attributes:
            template_id (None | str | Unset): One of the tenant's templates, for its devices of the model.
            hidden (bool | Unset): Not offered to the tenant. A device that is it keeps it.
     """

    template_id: None | str | Unset = UNSET
    hidden: bool | Unset = UNSET





    def to_dict(self) -> dict[str, Any]:
        template_id: None | str | Unset
        if isinstance(self.template_id, Unset):
            template_id = UNSET
        else:
            template_id = self.template_id

        hidden = self.hidden


        field_dict: dict[str, Any] = {}

        field_dict.update({
        })
        if template_id is not UNSET:
            field_dict["template_id"] = template_id
        if hidden is not UNSET:
            field_dict["hidden"] = hidden

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        def _parse_template_id(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        template_id = _parse_template_id(d.pop("template_id", UNSET))


        hidden = d.pop("hidden", UNSET)

        phone_model_override_request = cls(
            template_id=template_id,
            hidden=hidden,
        )

        return phone_model_override_request

