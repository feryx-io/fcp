from http import HTTPStatus
from typing import Any, cast
from urllib.parse import quote

import httpx

from ...client import AuthenticatedClient, Client
from ...types import Response, UNSET
from ... import errors

from ...models.error_response import ErrorResponse
from ...models.settings_saved_view import SettingsSavedView
from ...types import UNSET, Unset
from typing import cast



def _get_kwargs(
    node: str,
    key: str,
    *,
    confirm: str | Unset = UNSET,

) -> dict[str, Any]:
    

    

    params: dict[str, Any] = {}

    params["confirm"] = confirm


    params = {k: v for k, v in params.items() if v is not UNSET and v is not None}


    _kwargs: dict[str, Any] = {
        "method": "delete",
        "url": "/api/v1/system/settings/node/{node}/{key}".format(node=quote(str(node), safe=""),key=quote(str(key), safe=""),),
        "params": params,
    }


    return _kwargs



def _parse_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> ErrorResponse | SettingsSavedView:
    if response.status_code == 200:
        response_200 = SettingsSavedView.from_dict(response.json())



        return response_200

    response_default = ErrorResponse.from_dict(response.json())



    return response_default



def _build_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> Response[ErrorResponse | SettingsSavedView]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    node: str,
    key: str,
    *,
    client: AuthenticatedClient | Client,
    confirm: str | Unset = UNSET,

) -> Response[ErrorResponse | SettingsSavedView]:
    """ DELETE /system/settings/node/{node}/{key} — remove a node's own value:
    back to its kind's. A node runs one kind, so its id names the row.

    Args:
        node (str):
        key (str):
        confirm (str | Unset):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | SettingsSavedView]
     """


    kwargs = _get_kwargs(
        node=node,
key=key,
confirm=confirm,

    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)

def sync(
    node: str,
    key: str,
    *,
    client: AuthenticatedClient | Client,
    confirm: str | Unset = UNSET,

) -> ErrorResponse | SettingsSavedView | None:
    """ DELETE /system/settings/node/{node}/{key} — remove a node's own value:
    back to its kind's. A node runs one kind, so its id names the row.

    Args:
        node (str):
        key (str):
        confirm (str | Unset):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | SettingsSavedView
     """


    return sync_detailed(
        node=node,
key=key,
client=client,
confirm=confirm,

    ).parsed

async def asyncio_detailed(
    node: str,
    key: str,
    *,
    client: AuthenticatedClient | Client,
    confirm: str | Unset = UNSET,

) -> Response[ErrorResponse | SettingsSavedView]:
    """ DELETE /system/settings/node/{node}/{key} — remove a node's own value:
    back to its kind's. A node runs one kind, so its id names the row.

    Args:
        node (str):
        key (str):
        confirm (str | Unset):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | SettingsSavedView]
     """


    kwargs = _get_kwargs(
        node=node,
key=key,
confirm=confirm,

    )

    response = await client.get_async_httpx_client().request(
        **kwargs
    )

    return _build_response(client=client, response=response)

async def asyncio(
    node: str,
    key: str,
    *,
    client: AuthenticatedClient | Client,
    confirm: str | Unset = UNSET,

) -> ErrorResponse | SettingsSavedView | None:
    """ DELETE /system/settings/node/{node}/{key} — remove a node's own value:
    back to its kind's. A node runs one kind, so its id names the row.

    Args:
        node (str):
        key (str):
        confirm (str | Unset):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | SettingsSavedView
     """


    return (await asyncio_detailed(
        node=node,
key=key,
client=client,
confirm=confirm,

    )).parsed
